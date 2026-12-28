//! Human-readable formatting for schedule views, previews and dry-run checks.
use crate::format::{format_local_time, format_moment, provider_name};
use mms_dispatch::{Check, Current, Day, Free, Learning, Preview, Subscription, View};
use mms_domain::{AllowanceId, Field};
use mms_scheduler::decide::Explanation;
use std::fmt::Write;

const DAY_NAMES: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

pub fn subscription_name(sub: &Subscription) -> String {
    let providers: Vec<&str> = sub.uses.iter().map(|u| provider_name(u.provider)).collect();
    let base = if providers.is_empty() {
        "Unknown CLI".to_owned()
    } else {
        join_list(&providers)
    };
    if sub.model_groups.is_empty() {
        base
    } else {
        let groups: Vec<&str> = sub.model_groups.iter().map(String::as_str).collect();
        format!("{base} ({})", join_list(&groups))
    }
}

/// Shortest prefix (at least 8 chars) of `target` that distinguishes it among `subs`.
pub fn short_allowance_id(target: AllowanceId, subs: &[&Subscription]) -> String {
    let full = target.0.to_string();
    let others: Vec<String> = subs
        .iter()
        .filter(|s| s.pool.allowance != target)
        .map(|s| s.pool.allowance.0.to_string())
        .collect();
    for len in 8..=full.len() {
        let prefix = &full[..len];
        if !others.iter().any(|other| other.starts_with(prefix)) {
            return prefix.to_owned();
        }
    }
    full
}

pub fn format_view(view: &View, paused: bool, show_message: bool) -> String {
    let mut out = String::new();
    if paused {
        let _ = writeln!(out, "Scheduling: paused");
    } else {
        let _ = writeln!(
            out,
            "Scheduling: not paused (automatic sending is still not available)"
        );
    }
    if view.unsaved {
        let _ = writeln!(
            out,
            "Warning: Switching off couldn't be saved. Automatic sending is off now, but may be on again next time."
        );
    }

    if view.subscriptions.is_empty() && view.unplanned.is_empty() {
        let _ = writeln!(
            out,
            "\nNo subscriptions available for a schedule. Run `mms connect` to connect a provider."
        );
        return out;
    }

    let all_subs: Vec<&Subscription> = view.subscriptions.iter().collect();
    for sub in &view.subscriptions {
        out.push('\n');
        format_subscription(&mut out, sub, &all_subs, view.zone.as_deref(), show_message);
    }

    if !view.unplanned.is_empty() {
        let _ = writeln!(out, "\nNot available for a schedule:");
        for item in &view.unplanned {
            let _ = writeln!(
                out,
                "  {}: {} {}",
                provider_name(item.provider),
                item.why.reason,
                item.why.instead
            );
        }
    }

    out
}

fn format_subscription(
    out: &mut String,
    sub: &Subscription,
    all_subs: &[&Subscription],
    system_zone: Option<&str>,
    show_message: bool,
) {
    let _ = writeln!(out, "{}", subscription_name(sub));

    if shares_provider(sub, all_subs) {
        let _ = writeln!(
            out,
            "  Allowance: {}",
            short_allowance_id(sub.pool.allowance, all_subs)
        );
    }

    let status = match &sub.saved {
        Some(saved) => saved_status(saved),
        None => "No schedule",
    };
    let _ = writeln!(out, "  Status: {status}");

    for u in &sub.uses {
        let label = match &u.label {
            Field::Known(value) => value.as_str(),
            Field::Missing(_) => "account name not reported",
        };
        let plan = match &u.plan {
            Field::Known(value) => value.as_str(),
            Field::Missing(_) => "plan not reported",
        };
        let _ = writeln!(out, "  {}: {label}, {plan}", provider_name(u.provider));
    }
    if sub.uses.len() > 1 {
        let _ = writeln!(
            out,
            "  Note: These CLIs share one allowance, so they have one schedule."
        );
    }
    let unseen: Vec<&str> = sub
        .uses
        .iter()
        .filter(|u| !u.seen)
        .map(|u| provider_name(u.provider))
        .collect();
    if !sub.uses.is_empty() && unseen.len() == sub.uses.len() {
        let verb = if unseen.len() > 1 { "don't" } else { "doesn't" };
        let _ = writeln!(
            out,
            "  Note: {} {verb} show this subscription right now. Its schedule is kept.",
            join_list(&unseen)
        );
    }

    if let Some(saved) = &sub.saved {
        format_saved_details(out, sub, saved, system_zone, show_message);
    } else {
        let locked = unique_locked(sub);
        if !locked.is_empty() {
            let _ = writeln!(out, "  Automatic sending unavailable:");
            for why in locked {
                let _ = writeln!(out, "    - {} {}", why.reason, why.instead);
            }
        }
    }
}

fn format_saved_details(
    out: &mut String,
    sub: &Subscription,
    saved: &Current,
    system_zone: Option<&str>,
    show_message: bool,
) {
    let form = &sub.form;
    let zone_note = match system_zone {
        Some(sys) if !form.zone.is_empty() && sys != form.zone => {
            format!(" [this computer is set to {sys}; the schedule keeps its own zone]")
        }
        _ => String::new(),
    };
    let _ = writeln!(
        out,
        "  Hours: {}-{} ({}){zone_note}",
        form.start, form.end, form.zone
    );
    let _ = writeln!(out, "  Days: {}", format_weekdays(form.weekdays));
    if form.breaks.is_empty() {
        let _ = writeln!(out, "  Breaks: none");
    } else {
        let list: Vec<String> = form
            .breaks
            .iter()
            .map(|b| format!("{}-{}", b.start, b.end))
            .collect();
        let _ = writeln!(out, "  Breaks: {}", list.join(", "));
    }
    if form.days_off.is_empty() {
        let _ = writeln!(out, "  Days off: none");
    } else {
        let _ = writeln!(out, "  Days off: {}", form.days_off.join(", "));
    }
    match &form.request {
        Some(time) => {
            let _ = writeln!(out, "  Request: {time}");
        }
        None => {
            let _ = writeln!(out, "  Request: automatic");
        }
    }
    let estimate = form.active_minutes.trim();
    if estimate.is_empty() {
        let _ = writeln!(out, "  Estimate: none");
    } else {
        let _ = writeln!(out, "  Estimate: {estimate} min");
    }
    let _ = writeln!(out, "  Reserve: {}%", form.reserve);
    if show_message {
        let _ = writeln!(out, "  Message: {}", form.message);
    }
    let _ = writeln!(out, "  Reminder: {}", format_reminder(saved, form.reminder));

    let next_label = if saved.enabled {
        "Next request"
    } else {
        "Next possible request"
    };
    match &saved.next {
        Some(next) => {
            let suffix = if saved.enabled {
                ""
            } else {
                " (not sent while automatic sending is off)"
            };
            let _ = writeln!(
                out,
                "  {next_label}: {}{suffix}",
                format_moment(&next.request, None)
            );
        }
        None => {
            let _ = writeln!(out, "  {next_label}: none in the next workdays");
        }
    }

    if let Some(skipped) = &saved.skipped {
        let _ = writeln!(out, "  Skipped: {skipped}");
    }

    format_obstacles(out, saved);
}

pub fn format_obstacles(out: &mut String, saved: &Current) {
    if !saved.enabled {
        if !saved.obstacles.is_empty() {
            let _ = writeln!(out, "  Automatic sending unavailable:");
            for why in &saved.obstacles {
                let _ = writeln!(out, "    - {} {}", why.reason, why.instead);
            }
        } else if saved.next.is_none() {
            let _ = writeln!(out, "  Automatic sending unavailable:");
            let _ = writeln!(
                out,
                "    - None of the next workdays has a request left that would help."
            );
        }
    }
}

/// Human-readable reason why a saved schedule has no upcoming planned request.
pub fn no_next_request_reason(saved: &Current) -> String {
    if !saved.complete {
        return "The saved schedule is incomplete. Edit and save it to plan requests.".to_owned();
    }
    if let Some(preview) = &saved.preview {
        if let Some(limits) = &preview.limits {
            return format!("{} {}", limits.reason, limits.instead);
        }
        if let Some(note) = preview
            .days
            .iter()
            .find(|d| d.free.is_none())
            .and_then(|d| d.note.as_ref())
        {
            return format!("{} {}", note.reason, note.instead);
        }
    }
    if let Some(skipped) = &saved.skipped {
        format!("The request for {skipped} is skipped.")
    } else {
        "None of the next workdays has a request that would help.".to_owned()
    }
}

pub fn format_next_after_save(out: &mut String, sub: &Subscription) {
    let Some(saved) = &sub.saved else {
        return;
    };
    match &saved.next {
        Some(next) => {
            let label = if saved.enabled {
                "Next request"
            } else {
                "Next possible request"
            };
            let _ = writeln!(
                out,
                "{label}: {} ({})",
                format_moment(&next.request, None),
                sub.form.zone
            );
            if !saved.enabled {
                let _ = writeln!(out, "Automatic sending is off.");
            }
        }
        None => {
            let _ = writeln!(out, "Next request: none");
            let _ = writeln!(out, "Why: {}", no_next_request_reason(saved));
        }
    }
}

pub fn format_preview(name: &str, zone: &str, preview: &Preview, learn: bool) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Preview for {name} (not saved)");
    let _ = writeln!(out, "Time zone: {zone}");
    match preview.read_at {
        Some(read_at) => {
            let _ = writeln!(
                out,
                "Based on limits read {} by this computer's clock.",
                format_local_time(read_at, Some(zone))
            );
        }
        None => {
            let _ = writeln!(out, "No limits are known, so no request can be planned.");
        }
    }
    if let Some(limits) = &preview.limits {
        let _ = writeln!(out, "Limits: {} {}", limits.reason, limits.instead);
    }
    if let Some(reset) = &preview.reset {
        let _ = writeln!(
            out,
            "Current period resets: {} (as reported)",
            format_moment(reset, None)
        );
    }
    if preview.days.iter().any(|d| d.estimate.is_some()) {
        let _ = writeln!(
            out,
            "Waiting times are estimates from your active-minutes input. No provider reported them."
        );
    }

    let _ = writeln!(out, "\nNext workdays:");
    if preview.days.is_empty() {
        let _ = writeln!(out, "  None");
    } else {
        for day in &preview.days {
            format_day(&mut out, day);
        }
    }

    if learn {
        out.push('\n');
        format_learning(
            &mut out,
            preview.learning.as_ref(),
            zone,
            "--active-minutes",
        );
    }

    if let Some(check) = &preview.check {
        out.push('\n');
        format_check(&mut out, check);
    }

    out
}

pub fn format_day(out: &mut String, day: &Day) {
    let outcome = match day.free {
        Some(Free::DayOff) => "Day off, no request".to_owned(),
        Some(Free::Skipped) => "Skipped, no request".to_owned(),
        None => match &day.request {
            Some(req) if day.helps => format!("Request {}", format_moment(req, Some(&day.date))),
            Some(req) => format!(
                "Request {} would be skipped",
                format_moment(req, Some(&day.date))
            ),
            None => "No request".to_owned(),
        },
    };
    let _ = writeln!(out, "  {}  {outcome}", day.date);

    if let Some((start, end)) = &day.hours {
        let _ = writeln!(
            out,
            "    Hours: {} to {}",
            format_moment(start, Some(&day.date)),
            format_moment(end, Some(&start.date))
        );
    }
    if let Some(note) = &day.note {
        let _ = writeln!(out, "    Note: {} {}", note.reason, note.instead);
    }
    for adj in &day.adjustments {
        let _ = writeln!(out, "    Adjustment: {adj}");
    }
    if day.free.is_none()
        && day.request.is_some()
        && let Some(first_reset) = &day.first_reset
    {
        let _ = writeln!(
            out,
            "    First reset: {} (calculated, not reported)",
            format_moment(first_reset, Some(&day.date))
        );
    }
    if day.free.is_none()
        && let Some(est) = &day.estimate
    {
        let _ = writeln!(
            out,
            "    Without request: {}",
            format_wait_minutes(est.regular.wait_minutes)
        );
        if day.request.is_some() {
            let _ = writeln!(
                out,
                "    With request: {} (saves {})",
                format_wait_minutes(est.scheduled.wait_minutes),
                format_minutes(est.saved_minutes)
            );
        }
    }
}

pub fn format_learning(out: &mut String, learning: Option<&Learning>, zone: &str, field: &str) {
    let _ = writeln!(out, "Local history:");
    let Some(learning) = learning else {
        let _ = writeln!(
            out,
            "  Cannot compare local history with the current limits. Enter your own {field} estimate."
        );
        return;
    };
    let unit = if learning.sessions == 1 {
        "session"
    } else {
        "sessions"
    };
    let mut summary = format!("  {} comparable {unit}", learning.sessions);
    if let (Some((from, to)), Some((low, high))) = (&learning.dates, learning.spread) {
        let spread = if low == high {
            format!("{low}")
        } else {
            format!("{low}-{high}")
        };
        let _ = write!(summary, ", {from} to {to}; time to limit: {spread} min");
    }
    let _ = writeln!(summary, ". Excluded: {}.", learning.excluded);
    out.push_str(&summary);

    match &learning.recommendation {
        Some(best) => {
            let range = format_savings_range(best.range);
            let _ = writeln!(
                out,
                "  Median: {} min. A request at {} ({zone}) could cut waiting by {} min (estimated range: {range}).",
                best.minutes,
                format_moment(&best.request, None),
                best.saved
            );
        }
        None if learning.sessions < 5 => {
            let _ = writeln!(
                out,
                "  Needs five comparable sessions. Enter your own {field} estimate."
            );
        }
        None => {
            let _ = writeln!(
                out,
                "  No start time found that would reduce waiting. Keep your estimate."
            );
        }
    }
}

pub fn format_savings_range((low, high): (i64, i64)) -> String {
    if low < 0 {
        format!("{} min more to {high} min less waiting", -low)
    } else if low == high {
        format!("{low} min less waiting")
    } else {
        format!("{low}-{high} min less waiting")
    }
}

pub fn format_check(out: &mut String, check: &Check) {
    let _ = writeln!(out, "Dry run for {}:", format_moment(&check.request, None));
    let _ = writeln!(
        out,
        "  Compares what MilkMySub already knows with its rules. Sends nothing and runs no CLI."
    );
    let not_possible: Vec<&Explanation> = check
        .permission
        .iter()
        .chain(check.limitation.iter())
        .collect();
    let groups: [(&str, Vec<&Explanation>); 4] = [
        (
            "Not possible with this app or subscription now",
            not_possible,
        ),
        ("You can change this", check.changeable.iter().collect()),
        (
            "Temporary, checked again automatically",
            check.temporary.iter().collect(),
        ),
        ("Over for this workday", check.over.iter().collect()),
    ];
    let mut any = false;
    for (title, reasons) in groups {
        if reasons.is_empty() {
            continue;
        }
        any = true;
        let _ = writeln!(out, "  {title}:");
        for why in reasons {
            let _ = writeln!(out, "    - {} {}", why.reason, why.instead);
        }
    }
    if !any {
        let _ = writeln!(
            out,
            "  Nothing stands in the way now. Everything is checked again just before the request."
        );
    }
}

pub fn saved_status(saved: &Current) -> &'static str {
    if !saved.complete {
        "Incomplete schedule, nothing is sent"
    } else if saved.enabled {
        "Automatic sending is on"
    } else if saved.outdated {
        "Automatic sending is off until you confirm the changed schedule"
    } else {
        "Schedule saved, automatic sending is off"
    }
}

pub fn format_reminder(saved: &Current, chosen: bool) -> String {
    if !chosen {
        return "off".to_owned();
    }
    let Some(reminder) = &saved.reminder else {
        return "on (none until the schedule is complete)".to_owned();
    };
    if let Some(next) = &reminder.next {
        return format!("on, next {}", format_moment(next, None));
    }
    match &reminder.why {
        Some(why) => format!("on, none planned ({} {})", why.reason, why.instead),
        None => "on, none planned".to_owned(),
    }
}

pub fn unique_locked(sub: &Subscription) -> Vec<&Explanation> {
    let mut found: Vec<&Explanation> = Vec::new();
    for why in sub.uses.iter().filter_map(|u| u.locked.as_ref()) {
        if !found.iter().any(|existing| existing.reason == why.reason) {
            found.push(why);
        }
    }
    found
}

pub fn format_weekdays(days: [bool; 7]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < 7 {
        if !days[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i + 1 < 7 && days[i + 1] {
            i += 1;
        }
        if i - start >= 2 {
            parts.push(format!("{}-{}", DAY_NAMES[start], DAY_NAMES[i]));
        } else {
            for name in &DAY_NAMES[start..=i] {
                parts.push((*name).to_owned());
            }
        }
        i += 1;
    }
    if parts.is_empty() {
        "none".to_owned()
    } else {
        parts.join(", ")
    }
}

pub fn format_wait_minutes(minutes: u64) -> String {
    if minutes == 0 {
        "no waiting".to_owned()
    } else {
        format!("about {} of waiting", format_minutes(minutes))
    }
}

pub fn format_minutes(minutes: u64) -> String {
    let hours = minutes / 60;
    let rest = minutes % 60;
    match (hours, rest) {
        (0, r) => format!("{r} min"),
        (h, 0) => format!("{h} h"),
        (h, r) => format!("{h} h {r} min"),
    }
}

pub fn join_list(parts: &[&str]) -> String {
    match parts {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

pub fn shares_provider(sub: &Subscription, all_subs: &[&Subscription]) -> bool {
    sub.uses.iter().any(|u| {
        all_subs.iter().any(|other| {
            other.pool != sub.pool && other.uses.iter().any(|ou| ou.provider == u.provider)
        })
    })
}
