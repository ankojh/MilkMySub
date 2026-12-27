//! What became of each request, in words.
use crate::{
    form::DAY,
    preview::Moment,
    schedules::{Schedules, Use},
};
use mms_domain::ProviderId;
use mms_scheduler::decide::{Blocked, Explanation, Kind, Reason as Cause};
use mms_storage::{Entry, Filter, Outcome, Reason, TaskKind};
use serde::Serialize;
use time::Date;

/// The window asks for more in steps.
const MOST: u32 = 5000;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row {
    /// The kind of a queued task, without its data or result. None for a
    /// scheduled request.
    pub task: Option<TaskKind>,
    /// None when an older version of the app did not save it.
    pub provider: Option<ProviderId>,
    /// Every CLI that has used this subscription.
    pub uses: Vec<Use>,
    pub work_date: String,
    /// Of the schedule when this was planned.
    pub zone: String,
    pub planned: Moment,
    /// When the request went to the CLI, or may have.
    pub sent: Option<Moment>,
    /// A reset that the provider showed. Never an estimate.
    pub reset: Option<Moment>,
    pub outcome: Outcome,
    pub why: Explanation,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Rows {
    /// The newest first.
    pub rows: Vec<Row>,
    pub more: bool,
}

/// The code that is kept for a start that did not happen: what the user has to
/// know first.
pub(crate) fn code(blocked: &Blocked) -> Option<String> {
    let lasting = |reason: &&Cause| reason.kind() != Kind::Temporary;
    let reasons = &blocked.reasons;
    let reason = blocked
        .permission
        .or(reasons.iter().find(lasting).copied())
        .or(reasons.first().copied())?;
    let code = serde_json::to_value(reason).ok()?;
    code.as_str().map(Into::into)
}

/// None for anything but a code that this version knows.
pub(crate) fn cause(code: &str) -> Option<Cause> {
    serde_json::from_value(code.into()).ok()
}

/// What became of a queued task.
fn why_task(entry: &Entry) -> Explanation {
    let check = "Check the usage page of your provider. Add the task again if you still need it.";
    let again = "Add the task again, or do it yourself in the CLI of the provider.";
    let (reason, instead) = match (entry.outcome, entry.reason) {
        (Outcome::Open, _) => (
            "The app is working on this task.",
            "To stop it, use the computer or cancel the task.",
        ),
        (Outcome::Accepted | Outcome::Confirmed, _) => (
            "The provider answered. The result is in the task queue.",
            "Read the result before the app deletes it.",
        ),
        (Outcome::Uncertain, Some(Reason::UserReturned)) => (
            "The computer was used, so the app stopped this task. It can have used allowance. A stop does not give that back.",
            check,
        ),
        (Outcome::Uncertain, Some(Reason::Expired)) => (
            "The time for this task ended, so the app stopped it. It can have used allowance. A stop does not give that back.",
            check,
        ),
        (Outcome::Uncertain, Some(Reason::Interrupted)) => (
            "The app closed while this task ran. It can have used allowance. The app does not try again.",
            check,
        ),
        (Outcome::Uncertain, Some(Reason::UnknownDelivery)) => (
            "The CLI gave no clear answer. The task can have used allowance. The app does not try again.",
            check,
        ),
        (Outcome::Uncertain, _) => (
            "You stopped this task, or a check failed while it ran. It can have used allowance. A stop does not give that back.",
            check,
        ),
        (Outcome::Skipped, Some(Reason::Interrupted)) => (
            "The app closed before it sent this task. The app does not try again.",
            again,
        ),
        // It ended before the CLI could send it.
        (Outcome::Skipped, _) => (
            "A check failed just before this task. The app sent nothing.",
            "You do not need to do anything. The task is still in the queue.",
        ),
        _ => ("The app could not send this task.", again),
    };
    Explanation { reason, instead }
}

fn why(entry: &Entry) -> Explanation {
    if entry.task.is_some() {
        return why_task(entry);
    }
    let cause = entry.block.as_deref().and_then(cause);
    let nothing = "You don't need to do anything.";
    let by_hand = "You can send the first message yourself.";
    let (reason, instead) = match (entry.outcome, entry.reason) {
        (Outcome::Open, _) => ("The app is working on this request.", nothing),
        (Outcome::Accepted, _) => (
            "The CLI took the request. The provider has not shown a reset for it.",
            nothing,
        ),
        (Outcome::Confirmed, _) => (
            "The CLI took the request, and the provider showed when its period resets.",
            nothing,
        ),
        (Outcome::Uncertain, _) => (
            "The request may have been sent. It counts as sent, so the app does not try again.",
            "Check the CLI, or the usage page of your provider.",
        ),
        _ if cause.is_some() => return cause.unwrap_or(Cause::NoReading).explain(),
        (_, Some(Reason::Paused)) => ("Scheduling was paused.", "Resume it in Settings."),
        (_, Some(Reason::Expired)) => (
            "It was too late, or an early message would not have helped.",
            by_hand,
        ),
        (_, Some(Reason::Interrupted)) => ("The app closed before it sent anything.", by_hand),
        (_, Some(Reason::ProviderRejected)) => (
            "The provider refused the request.",
            "Check the CLI, or the usage page of your provider.",
        ),
        (_, Some(Reason::NotSent)) => ("The request could not be sent.", by_hand),
        (_, Some(Reason::Ineligible)) => (
            "The schedule or the connection changed, or a check failed. Nothing was sent.",
            by_hand,
        ),
        _ => ("The reason is not known. Nothing was sent.", by_hand),
    };
    Explanation { reason, instead }
}

fn valid(day: &Option<String>) -> bool {
    day.as_ref().is_none_or(|day| Date::parse(day, DAY).is_ok())
}

impl Schedules {
    /// None when the dates are not possible or the store gave no answer.
    pub fn activity(&self, filter: &Filter, limit: u32) -> Option<Rows> {
        if !valid(&filter.from) || !valid(&filter.until) {
            return None;
        }
        let limit = limit.clamp(1, MOST);
        let read = self.store(|store| {
            let (entries, more) = store.activity(filter, limit)?;
            let mut pools: Vec<(_, _)> = vec![];
            for entry in &entries {
                if !pools.iter().any(|(pool, _)| *pool == entry.pool) {
                    pools.push((entry.pool, store.uses(entry.pool)?));
                }
            }
            Ok((entries, pools, more))
        });
        let (entries, pools, more) = read.ok()?;
        let sources = self.sources.refresher.subscriptions().subscriptions;
        let named = pools
            .into_iter()
            .map(|(pool, stored)| (pool, self.uses(&sources, pool, stored)));
        let named: Vec<_> = named.collect();
        let row = |entry: Entry| {
            let uses = named.iter().find(|(pool, _)| *pool == entry.pool);
            let uses = uses.map_or(vec![], |(_, uses)| uses.clone());
            // An older version did not save the zone.
            let zone = entry.zone.clone().unwrap_or("UTC".into());
            let moment = |at| Moment::new(&zone, at);
            Some(Row {
                task: entry.task,
                planned: moment(entry.planned)?,
                sent: entry.sent.and_then(moment),
                reset: entry.reset.and_then(moment),
                provider: entry.provider,
                uses,
                work_date: entry.work_date.to_string(),
                outcome: entry.outcome,
                why: why(&entry),
                zone,
            })
        };
        Some(Rows {
            rows: entries.into_iter().filter_map(row).collect(),
            more,
        })
    }
}
