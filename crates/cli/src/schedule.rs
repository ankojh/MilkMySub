//! `mms schedule`, `mms pause`, and `mms resume` commands.
use crate::{
    app::{self, App},
    format::{format_moment, provider_cli_name, provider_name},
    output,
    schedule_format::{
        format_next_after_save, format_preview, format_view, short_allowance_id, subscription_name,
    },
};
use clap::{Args, ValueEnum};
use mms_dispatch::{Form, Pause, Refused, Subscription, View};
use mms_domain::{Field, ProviderId};
use std::fmt::Write;

#[derive(Clone, Copy, ValueEnum)]
pub enum Toggle {
    On,
    Off,
}

/// Shared schedule edit options for `mms schedule set` and `mms schedule preview`.
#[derive(Args, Default)]
pub struct EditArgs {
    /// Work start time (HH:MM)
    #[arg(long, value_name = "HH:MM")]
    pub start: Option<String>,
    /// Work end time (HH:MM)
    #[arg(long, value_name = "HH:MM")]
    pub end: Option<String>,
    /// Schedule time zone (IANA name, e.g. Europe/Berlin)
    #[arg(long, value_name = "IANA")]
    pub zone: Option<String>,
    /// Workdays, e.g. mon-fri or mon,wed,fri
    #[arg(long, value_name = "DAYS")]
    pub days: Option<String>,
    /// Break window HH:MM-HH:MM (repeatable; replaces all breaks)
    #[arg(
        long = "break",
        value_name = "HH:MM-HH:MM",
        conflicts_with = "no_breaks"
    )]
    pub breaks: Vec<String>,
    /// Remove all breaks
    #[arg(long)]
    pub no_breaks: bool,
    /// Day off YYYY-MM-DD (repeatable; replaces all days off)
    #[arg(
        long = "day-off",
        value_name = "YYYY-MM-DD",
        conflicts_with = "no_days_off"
    )]
    pub days_off: Vec<String>,
    /// Remove all days off
    #[arg(long)]
    pub no_days_off: bool,
    /// Fixed request time (HH:MM) or `auto` to let MilkMySub find the time
    #[arg(long, value_name = "HH:MM|auto")]
    pub request: Option<String>,
    /// Estimated active work minutes until reaching the short limit
    #[arg(long, value_name = "N")]
    pub active_minutes: Option<String>,
    /// Percentage of every limit to keep in reserve (0-100)
    #[arg(long, value_name = "N")]
    pub reserve: Option<String>,
    /// Message text to send
    #[arg(long, value_name = "TEXT")]
    pub message: Option<String>,
    /// Remind to send the first message manually
    #[arg(long, value_name = "on|off")]
    pub reminder: Option<Toggle>,
}

impl EditArgs {
    fn is_empty(&self) -> bool {
        self.start.is_none()
            && self.end.is_none()
            && self.zone.is_none()
            && self.days.is_none()
            && self.breaks.is_empty()
            && !self.no_breaks
            && self.days_off.is_empty()
            && !self.no_days_off
            && self.request.is_none()
            && self.active_minutes.is_none()
            && self.reserve.is_none()
            && self.message.is_none()
            && self.reminder.is_none()
    }
}

pub fn show(app: &App, show_message: bool, json: bool) -> i32 {
    let view = match load_readable_view(app) {
        Ok(view) => view,
        Err(code) => return code,
    };
    if json {
        return output::print_json(&view, "schedules");
    }
    let paused = match app.try_store(|store| store.preferences()) {
        Ok(prefs) => !prefs.scheduling,
        Err(reason) => {
            app::report_unavailable(reason);
            return 1;
        }
    };
    let text = format_view(&view, paused, show_message);
    output::print_stdout(&text)
}

pub fn set(app: &App, provider: ProviderId, allowance: Option<&str>, edit: &EditArgs) -> i32 {
    if edit.is_empty() {
        output::write_stderr(
            "No schedule options were given. Pass at least one option to change.\n",
        );
        return 2;
    }
    let view = match load_readable_view(app) {
        Ok(view) => view,
        Err(code) => return code,
    };
    let sub = match resolve_subscription(&view, provider, allowance) {
        Ok(sub) => sub,
        Err(code) => return code,
    };
    let mut form = sub.form.clone();
    if let Err(err) = apply_edit(&mut form, edit) {
        output::write_stderr(&format!("{err}\n"));
        return 2;
    }
    let revision = sub.saved.as_ref().map_or(0, |s| s.revision);
    let new_revision = match app.schedules.save(sub.pool, revision, &form) {
        Ok(rev) => rev,
        Err(refused) => {
            report_refused(refused, false);
            return 1;
        }
    };

    let after = app.schedules.view();
    if !after.readable {
        output::write_stderr("Schedule saved, but the updated view couldn't be read.\n");
        return 1;
    }
    let mut out = format!(
        "Saved schedule for {} (revision {new_revision}).\n",
        subscription_name(sub)
    );
    if let Some(updated) = after.subscriptions.iter().find(|s| s.pool == sub.pool) {
        format_next_after_save(&mut out, updated);
    }
    output::print_stdout(&out)
}

pub fn preview(
    app: &App,
    provider: ProviderId,
    allowance: Option<&str>,
    edit: &EditArgs,
    learn: bool,
    json: bool,
) -> i32 {
    let view = match load_readable_view(app) {
        Ok(view) => view,
        Err(code) => return code,
    };
    let sub = match resolve_subscription(&view, provider, allowance) {
        Ok(sub) => sub,
        Err(code) => return code,
    };
    let mut form = sub.form.clone();
    if let Err(err) = apply_edit(&mut form, edit) {
        output::write_stderr(&format!("{err}\n"));
        return 2;
    }
    let preview = match app.schedules.preview_edit(sub.pool, &form, learn) {
        Ok(preview) => preview,
        Err(refused) => {
            report_refused(refused, true);
            return 1;
        }
    };
    if json {
        return output::print_json(&preview, "schedule preview");
    }
    let name = subscription_name(sub);
    let text = format_preview(&name, &form.zone, &preview, learn);
    output::print_stdout(&text)
}

pub fn skip(app: &App, provider: ProviderId, allowance: Option<&str>) -> i32 {
    let view = match load_readable_view(app) {
        Ok(view) => view,
        Err(code) => return code,
    };
    let sub = match resolve_subscription(&view, provider, allowance) {
        Ok(sub) => sub,
        Err(code) => return code,
    };
    let name = subscription_name(sub);
    let Some(saved) = &sub.saved else {
        output::write_stderr(&format!("No saved schedule for {name}. Nothing to skip.\n"));
        return 1;
    };
    if let Some(already) = &saved.skipped {
        output::write_stderr(&format!(
            "The request for {already} is already skipped. Run `mms schedule unskip {}` first.\n",
            provider_cli_name(provider)
        ));
        return 1;
    }
    let Some(next) = &saved.next else {
        output::write_stderr(&format!(
            "There is no upcoming request to skip for {name}.\n"
        ));
        return 1;
    };
    match app
        .schedules
        .skip(sub.pool, saved.revision, &next.work_date)
    {
        Ok(_) => output::print_stdout(&format!(
            "Skipped the request for {} ({}) on {name}.\n",
            next.work_date,
            format_moment(&next.request, Some(&next.work_date))
        )),
        Err(refused) => {
            report_refused(refused, false);
            1
        }
    }
}

pub fn unskip(app: &App, provider: ProviderId, allowance: Option<&str>) -> i32 {
    let view = match load_readable_view(app) {
        Ok(view) => view,
        Err(code) => return code,
    };
    let sub = match resolve_subscription(&view, provider, allowance) {
        Ok(sub) => sub,
        Err(code) => return code,
    };
    let name = subscription_name(sub);
    let Some(saved) = &sub.saved else {
        output::write_stderr(&format!("No saved schedule for {name}.\n"));
        return 1;
    };
    let Some(skipped) = &saved.skipped else {
        return output::print_stdout(&format!(
            "No request is currently skipped for {name}. Nothing changed.\n"
        ));
    };
    match app.schedules.undo_skip(sub.pool, saved.revision) {
        Ok(_) => output::print_stdout(&format!("Removed skip for {skipped} on {name}.\n")),
        Err(refused) => {
            report_refused(refused, false);
            1
        }
    }
}

/// Keep the exact terms on screen even when the subscriptions refresh.
pub struct Approval {
    pub pool: mms_domain::PoolId,
    pub revision: u32,
    pub first: mms_domain::UtcInstant,
    pub text: String,
}

pub fn approval(sub: &Subscription) -> Result<Approval, String> {
    let saved = sub.saved.as_ref().ok_or("Save a schedule first.")?;
    if saved.enabled {
        return Err("Automatic sending is already on.".into());
    }
    if let Some(block) = saved.obstacles.first() {
        return Err(format!("{} {}", block.reason, block.instead));
    }
    let next = &saved.next.as_ref().ok_or("No upcoming request.")?.request;
    let form = &sub.form;
    let label = sub
        .uses
        .iter()
        .find(|u| u.provider == form.provider)
        .and_then(|u| match &u.label {
            Field::Known(name) => Some(name.clone()),
            _ => None,
        })
        .unwrap_or_else(|| sub.pool.allowance.0.to_string());
    let text = format!(
        "Enable automatic sending with {} for {}?\nWork: {} {}–{} ({})\nFirst request: {} {} ({})\nMessage: “{}”\nOnce per eligible workday, up to 10 minutes late. Usage can round to zero. Requests use quota. Turn off paid extras first to avoid charges.",
        provider_name(form.provider),
        label,
        crate::schedule_format::format_weekdays(form.weekdays),
        form.start,
        form.end,
        form.zone,
        next.date,
        next.time,
        form.zone,
        crate::live::escape_hidden(&form.message)
    );
    Ok(Approval {
        pool: sub.pool,
        revision: saved.revision,
        first: next.at,
        text,
    })
}

pub fn on(app: &App, provider: ProviderId, allowance: Option<&str>) -> i32 {
    use std::io::IsTerminal;
    let view = match load_readable_view(app) {
        Ok(view) => view,
        Err(code) => return code,
    };
    let sub = match resolve_subscription(&view, provider, allowance) {
        Ok(sub) => sub,
        Err(code) => return code,
    };
    let review = match approval(sub) {
        Ok(review) => review,
        Err(why) => {
            output::write_stderr(&format!("{why}\n"));
            return 1;
        }
    };
    if !std::io::stdout().is_terminal() {
        output::write_stderr("Review and confirm the schedule in a terminal.\n");
        return 1;
    }
    let prompt = format!("{}\nEnable this schedule?", review.text);
    if let Err(code) = output::require_confirm(&prompt, "Confirm in a terminal.", false) {
        return code;
    }
    match app
        .schedules
        .enable(review.pool, review.revision, review.first)
    {
        Ok(_) => output::print_stdout(
            "Automatic sending is on. Run mms and resume scheduling if paused.\n",
        ),
        Err(refused) => {
            report_refused(refused, false);
            1
        }
    }
}

pub fn off(app: &App, provider: Option<ProviderId>, allowance: Option<&str>, all: bool) -> i32 {
    if all {
        if let Err(err) = crate::schedule_actions::disable(&app.schedules, None) {
            output::write_stderr(&format!("{err}\n"));
            return 1;
        }
        return output::print_stdout("All schedules are switched off.\n");
    }

    let Some(provider) = provider else {
        output::write_stderr("Specify a subscription provider or pass --all.\n");
        return 2;
    };
    let view = match load_readable_view(app) {
        Ok(view) => view,
        Err(code) => return code,
    };
    let sub = match resolve_subscription(&view, provider, allowance) {
        Ok(sub) => sub,
        Err(code) => return code,
    };
    let name = subscription_name(sub);
    if let Err(err) = crate::schedule_actions::disable(&app.schedules, Some(sub.pool)) {
        output::write_stderr(&format!("{err}\n"));
        return 1;
    }
    output::print_stdout(&format!("Automatic sending is switched off for {name}.\n"))
}

pub fn set_paused(app: &App, pause: bool) -> i32 {
    let saved = app.try_store(|store| {
        let mut prefs = store.preferences()?;
        prefs.scheduling = !pause;
        store.set_preferences(&prefs)
    });
    if let Err(reason) = saved {
        app::report_unavailable(reason);
        return 1;
    }
    // `send.rs` checks the saved pause before every start, so a saved pause
    // also holds in an open desktop app; `resume` cannot clear an open app's
    // own in-memory pause until resumed there or restarted.
    let text = if pause {
        "Scheduling paused.\nNote: The pause also holds in an open MilkMySub desktop app, though its window may show the old state until it restarts.\n"
    } else {
        "Scheduling resumed.\nEnabled schedules can send while mms or the desktop app is open.\nNote: If the MilkMySub desktop app is open and paused, it stays paused until you resume it there or restart it.\n"
    };
    output::print_stdout(text)
}

fn load_readable_view(app: &App) -> Result<View, i32> {
    if let Err(reason) = app.try_resume(None) {
        app::report_unavailable(reason);
        return Err(1);
    }
    if app.interrupted() {
        return Err(130);
    }
    let view = app.schedules.view();
    if !view.readable {
        output::write_stderr(
            "The saved schedules can't be read. Nothing is sent as long as they can't be read.\n",
        );
        return Err(1);
    }
    Ok(view)
}

fn resolve_subscription<'a>(
    view: &'a View,
    provider: ProviderId,
    allowance: Option<&str>,
) -> Result<&'a Subscription, i32> {
    let matching: Vec<&Subscription> = view
        .subscriptions
        .iter()
        .filter(|sub| sub.uses.iter().any(|u| u.provider == provider))
        .collect();

    if matching.is_empty() {
        let mut err = String::new();
        let unplanned: Vec<_> = view
            .unplanned
            .iter()
            .filter(|item| item.provider == provider)
            .collect();
        if !unplanned.is_empty() {
            let _ = writeln!(
                err,
                "{} is not available for a schedule:",
                provider_name(provider)
            );
            for item in unplanned {
                let _ = writeln!(err, "  {} {}", item.why.reason, item.why.instead);
            }
        } else {
            let _ = writeln!(
                err,
                "No subscription found for {}. Run `mms connect {}` or `mms schedule` to check available subscriptions.",
                provider_name(provider),
                provider_cli_name(provider)
            );
        }
        output::write_stderr(&err);
        return Err(1);
    }

    if let Some(raw_prefix) = allowance {
        let prefix = raw_prefix.trim().to_ascii_lowercase();
        if prefix.is_empty() {
            output::write_stderr("--allowance: Enter the start of an allowance ID.\n");
            return Err(2);
        }
        let filtered: Vec<&Subscription> = matching
            .iter()
            .copied()
            .filter(|sub| sub.pool.allowance.0.to_string().starts_with(&prefix))
            .collect();
        return match filtered.as_slice() {
            [only] => Ok(*only),
            [] => {
                let mut err = format!(
                    "No {} subscription has an allowance ID starting with `{prefix}`. Available allowances:\n",
                    provider_name(provider)
                );
                list_allowances(&mut err, provider, &matching);
                output::write_stderr(&err);
                Err(1)
            }
            many => {
                let mut err = format!(
                    "`{prefix}` matches more than one {} subscription. Pass more characters with --allowance:\n",
                    provider_name(provider)
                );
                list_allowances(&mut err, provider, many);
                output::write_stderr(&err);
                Err(1)
            }
        };
    }

    if matching.len() == 1 {
        return Ok(matching[0]);
    }

    let mut err = format!(
        "{} has more than one subscription. Pick one with --allowance <ID-START>:\n",
        provider_name(provider)
    );
    list_allowances(&mut err, provider, &matching);
    output::write_stderr(&err);
    Err(1)
}

fn list_allowances(out: &mut String, provider: ProviderId, subs: &[&Subscription]) {
    for sub in subs {
        let id = short_allowance_id(sub.pool.allowance, subs);
        let detail = sub
            .uses
            .iter()
            .find(|u| u.provider == provider)
            .map(|u| {
                let label = match &u.label {
                    Field::Known(v) => v.as_str(),
                    Field::Missing(_) => "account name not reported",
                };
                let plan = match &u.plan {
                    Field::Known(v) => v.as_str(),
                    Field::Missing(_) => "plan not reported",
                };
                format!("{label}, {plan}")
            })
            .unwrap_or_default();
        let groups = if sub.model_groups.is_empty() {
            String::new()
        } else {
            format!(" ({})", sub.model_groups.join(", "))
        };
        let _ = writeln!(out, "  {id}  {detail}{groups}");
    }
}

fn apply_edit(form: &mut Form, edit: &EditArgs) -> Result<(), String> {
    if let Some(start) = &edit.start {
        form.start = start.clone();
    }
    if let Some(end) = &edit.end {
        form.end = end.clone();
    }
    if let Some(zone) = &edit.zone {
        form.zone = zone.clone();
    }
    if let Some(days) = &edit.days {
        form.weekdays = parse_days(days)?;
    }
    if edit.no_breaks {
        form.breaks.clear();
    } else if !edit.breaks.is_empty() {
        form.breaks = edit
            .breaks
            .iter()
            .map(|raw| match raw.split_once('-') {
                Some((start, end)) => Pause {
                    start: start.trim().to_owned(),
                    end: end.trim().to_owned(),
                },
                None => Pause {
                    start: raw.trim().to_owned(),
                    end: String::new(),
                },
            })
            .collect();
    }
    if edit.no_days_off {
        form.days_off.clear();
    } else if !edit.days_off.is_empty() {
        form.days_off = edit.days_off.clone();
    }
    if let Some(request) = &edit.request {
        if request.trim().eq_ignore_ascii_case("auto") {
            form.request = None;
        } else {
            form.request = Some(request.clone());
        }
    }
    if let Some(active) = &edit.active_minutes {
        form.active_minutes = active.clone();
    }
    if let Some(reserve) = &edit.reserve {
        form.reserve = reserve.clone();
    }
    if let Some(message) = &edit.message {
        form.message = message.clone();
    }
    if let Some(reminder) = edit.reminder {
        form.reminder = matches!(reminder, Toggle::On);
    }
    Ok(())
}

fn parse_days(input: &str) -> Result<[bool; 7], String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok([false; 7]);
    }
    let mut days = [false; 7];
    for part in trimmed.split(',') {
        let token = part.trim();
        if token.is_empty() {
            return Err(
                "--days: Invalid workday list. Use names or ranges such as mon-fri or mon,wed,fri."
                    .to_owned(),
            );
        }
        if let Some((from_str, to_str)) = token.split_once('-') {
            let from = parse_weekday(from_str)?;
            let to = parse_weekday(to_str)?;
            if from <= to {
                for slot in &mut days[from..=to] {
                    *slot = true;
                }
            } else {
                for slot in &mut days[from..7] {
                    *slot = true;
                }
                for slot in &mut days[0..=to] {
                    *slot = true;
                }
            }
        } else {
            let day = parse_weekday(token)?;
            days[day] = true;
        }
    }
    Ok(days)
}

fn parse_weekday(raw: &str) -> Result<usize, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mon" | "monday" => Ok(0),
        "tue" | "tuesday" => Ok(1),
        "wed" | "wednesday" => Ok(2),
        "thu" | "thursday" => Ok(3),
        "fri" | "friday" => Ok(4),
        "sat" | "saturday" => Ok(5),
        "sun" | "sunday" => Ok(6),
        _ => Err(
            "--days: Unknown workday. Use mon, tue, wed, thu, fri, sat or sun (e.g. mon-fri or mon,wed,fri)."
                .to_owned(),
        ),
    }
}

fn report_refused(refused: Refused, is_preview: bool) {
    let mut err = String::new();
    match refused {
        Refused::Problems(problems) => {
            if is_preview {
                let _ = writeln!(err, "Cannot preview with these options:");
            } else {
                let _ = writeln!(err, "Nothing was saved. Fix these options:");
            }
            for problem in problems {
                let option = field_to_option(&problem.field);
                let _ = writeln!(err, "  {option}: {}", problem.text);
            }
        }
        Refused::Outdated => {
            let _ = writeln!(
                err,
                "This schedule was changed in the meantime. Run `mms schedule` to check it, then try again."
            );
        }
        Refused::Moved => {
            let _ = writeln!(
                err,
                "The next request has changed in the meantime. Run `mms schedule` to check it, then try again."
            );
        }
        Refused::NotPossible(reasons) => {
            let _ = writeln!(err, "Nothing was changed.");
            for why in reasons {
                let _ = writeln!(err, "  {} {}", why.reason, why.instead);
            }
        }
        Refused::NotSaved => {
            let _ = writeln!(
                err,
                "This couldn't be saved. Check free disk space and permissions, then try again."
            );
        }
    }
    output::write_stderr(&err);
}

/// Translates `Form::check` field names into the matching CLI option names.
fn field_to_option(field: &str) -> String {
    match field {
        "start" => "--start".to_owned(),
        "end" => "--end".to_owned(),
        "zone" => "--zone".to_owned(),
        "weekdays" => "--days".to_owned(),
        "request" => "--request".to_owned(),
        "active_minutes" => "--active-minutes".to_owned(),
        "reserve" => "--reserve".to_owned(),
        "message" => "--message".to_owned(),
        "reminder" => "--reminder".to_owned(),
        "provider" => "subscription".to_owned(),
        other => {
            if let Some(index) = other.strip_prefix("breaks.") {
                match index.parse::<usize>() {
                    Ok(n) => format!("--break #{}", n + 1),
                    Err(_) => "--break".to_owned(),
                }
            } else if let Some(index) = other.strip_prefix("days_off.") {
                match index.parse::<usize>() {
                    Ok(n) => format!("--day-off #{}", n + 1),
                    Err(_) => "--day-off".to_owned(),
                }
            } else {
                format!("--{}", other.replace('_', "-"))
            }
        }
    }
}
