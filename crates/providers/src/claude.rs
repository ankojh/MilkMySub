//! Reads the Claude Code sign-in, and its subscription usage limits.
//!
//! `claude auth status` reads local state. From Claude Code 2.1.358 on,
//! `claude -p "/usage"` runs as a local command (`num_turns: 0`, no prompt
//! sent) and reports five-hour and weekly limits for first-party subscription
//! sign-ins. The desktop app's optional status line helper remains as a
//! fallback when `/usage` gives nothing. Only direct readings for the same first-party account before
//! and after /usage can be used for a scheduled start.
use crate::{
    catalog::Catalog,
    check::{Answer, Checked, unanswered},
    clock::utc,
    compatibility::{claude_rule, compatibility},
    launch::Executable,
    process::{Call, Operation, Outcome as RunOutcome, Output, run},
    samples::{FIVE_HOURS, Limits, Link, Sample, WEEK},
    start::{answer, receipt, send},
    status_line::StatusLine,
    values::{local_id, text},
};
use mms_domain::{
    AccountId, AccountRef, AllowanceId, Auth, Billing, Field, Freshness, Identity, Installation,
    InstallationId, JobPermission, Meter, MeterId, Missing, Percentage, Period, Permission, Pool,
    PoolId, ProviderId, Reading, Scope, Snapshot, Source, StartEvidence, Usage, UtcInstant,
    Version, Window, WorkspaceId,
    adapter::{
        Adapter, AdapterError, Capabilities, Inspection, JobAnswer, Outcome, Receipt, Request,
        WallClock,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, from_slice};
use std::{cmp::Ordering, env, ffi::OsString, num::NonZeroU32, sync::Arc, time::Duration};
use time::{Date, Month, OffsetDateTime, Time, format_description::well_known::Rfc3339};
use uuid::Uuid;

const CLAUDE: ProviderId = ProviderId::ClaudeCode;
/// A sample older than this is shown as old. Other apps use the same limits.
const FRESH: i64 = 60 * 60;
const DAY: i64 = 24 * 60 * 60;
/// Older versions may treat `/usage` as a prompt, so never run `-p` below this.
const USAGE_MIN_VERSION: (u64, u64, u64) = (2, 1, 358);

/// Local command read checked with 2.1.358; sends no prompt (`num_turns: 0`).
const USAGE: &[&str] = &[
    "-p",
    "/usage",
    "--output-format",
    "json",
    "--safe-mode",
    "--strict-mcp-config",
    "--no-session-persistence",
];

/// Why a subscription has no limits to show.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoLimits {
    /// The installed CLI is older than 2.1.358 (or its version is unknown), so
    /// `/usage` is never run.
    OlderCli,
    /// `/usage` did not report usable limits and no status line helper runs.
    Unavailable,
    /// No session has passed on limits for this sign-in yet.
    Waiting,
    /// The earlier limits belonged to another sign-in and were deleted.
    SignInChanged,
    /// Claude Code reports nothing that tells this sign-in from the next one.
    SignInUnclear,
    /// The app's own folder cannot be written.
    StorageFailed,
}

// Checked with 2.1.358 against a loopback server. See docs/providers/claude-code.md.
const PRINT: &[&str] = &[
    "-p",
    "--max-turns",
    "1",
    "--output-format",
    "json",
    "--tools",
    "",
    "--no-session-persistence",
    "--safe-mode",
    "--strict-mcp-config",
    "--disable-slash-commands",
    "--permission-mode",
    "dontAsk",
    "--setting-sources",
    "",
];

pub(crate) const START_ENV: &[(&str, &str)] = &[
    ("CLAUDE_CODE_MAX_RETRIES", "0"),
    ("CLAUDE_CODE_DISABLE_NONSTREAMING_FALLBACK", "1"),
    ("CLAUDE_CODE_DISABLE_MODEL_ACCESS_FALLBACK", "1"),
    ("CLAUDE_CODE_DISABLE_REFUSAL_FALLBACK", "1"),
    ("CLAUDE_CODE_DISABLE_REPLAYED_THINKING_PROBE", "1"),
    ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
];

/// What a supported usage source would have to confirm in addition to auth
/// status. Neither a status-line sample nor `/usage` establishes these (C2, C3).
#[derive(Clone, Copy)]
struct Eligibility {
    link: Link,
    pool: PoolId,
    billing: Billing,
    observed: UtcInstant,
}

pub struct Claude {
    scheduled: bool,
    /// `JobPermission::of`, except for a fake CLI.
    job_permission: JobPermission,
    catalog: Arc<Catalog>,
    clock: Arc<dyn WallClock>,
    status_line: StatusLine,
    #[cfg(debug_assertions)]
    fixture: Option<(Permission, Option<Eligibility>)>,
}

struct Account {
    pool: Option<PoolId>,
    label: Option<String>,
    auth: Auth,
    billing: Billing,
    plan: Option<String>,
    /// Differs after every sign-in. Only for a subscription.
    sign_in: Option<Uuid>,
    expires: Option<OffsetDateTime>,
}

/// A missing row is different from explicit zero usage without a reset.
enum Limit {
    Empty,
    Reported(Sample),
}

struct SnapshotLimits {
    sign_in: Uuid,
    folder: Uuid,
    source: Source,
    five_hour: Option<Limit>,
    seven_day: Option<Limit>,
}

struct DirectLimits {
    subscription: bool,
    five_hour: Option<Limit>,
    seven_day: Option<Limit>,
}

enum UsageFailure {
    Cancelled,
    ExpiresMismatch,
    Error(AdapterError),
}

struct Read {
    snapshot: Snapshot,
    limits_problem: Option<NoLimits>,
    refresh_problem: Option<AdapterError>,
}

impl Claude {
    pub fn new(catalog: Arc<Catalog>, clock: Arc<dyn WallClock>, status_line: StatusLine) -> Self {
        Self {
            scheduled: false,
            job_permission: JobPermission::of(CLAUDE),
            catalog,
            clock,
            status_line,
            #[cfg(debug_assertions)]
            fixture: None,
        }
    }

    pub fn with_scheduled_starts(mut self) -> Self {
        self.scheduled = true;
        self
    }

    /// For tests with a fake CLI.
    pub fn with_job_permission(mut self, permission: JobPermission) -> Self {
        self.job_permission = permission;
        self
    }

    /// Tests only. Bind a synthetic confirmation of inactivity and billing
    /// to the sign-in at scheduling time, never the one seen at execution.
    #[cfg(debug_assertions)]
    pub fn with_fake_start(
        mut self,
        permission: Permission,
        pool: PoolId,
        billing: Billing,
    ) -> Self {
        self.fixture = Some((
            permission,
            self.status_line.samples().link().map(|link| Eligibility {
                link,
                pool,
                billing,
                observed: self.clock.now(),
            }),
        ));
        self
    }

    fn start_checks(&self) -> (Permission, Option<Eligibility>) {
        #[cfg(debug_assertions)]
        if let Some(fixture) = self.fixture {
            return fixture;
        }
        if self.scheduled {
            return (Permission::scheduled(CLAUDE), None);
        }
        (Permission::of(CLAUDE), None)
    }

    pub fn status_line(&self) -> &StatusLine {
        &self.status_line
    }

    /// Read the CLI in use now, for the window.
    pub fn check(&self) -> Checked<NoLimits> {
        let answer = match self.catalog.executable(CLAUDE) {
            Err(reason) => Answer::NoCli(reason),
            Ok(_) => match self.read(None) {
                Err(error) => Answer::Failed(error),
                Ok(read) => Answer::Read {
                    snapshot: read.snapshot.into(),
                    limits_problem: read.limits_problem,
                },
            },
        };
        let version = self.catalog.known_version(CLAUDE);
        let report = compatibility(CLAUDE, version.as_deref());
        Checked {
            sign_in: report.inspect,
            limits: report.refresh,
            version,
            answer,
        }
    }

    fn read(&self, id: Option<InstallationId>) -> Outcome<Read> {
        let _running = self.catalog.enter().ok_or(AdapterError::Cancelled)?;
        let (executable, installation) = self.catalog.installation(CLAUDE)?;
        if id.is_some_and(|id| id != installation.id) {
            return Err(AdapterError::IncompatibleCli);
        }
        let _busy = self.status_line.lock();
        // Limits first: whatever is added while the CLI answers may already
        // belong to a newer sign-in than the one in its answer.
        let samples = self.status_line.samples();
        let link = samples.link();
        let fallback_limits = link.and_then(|link| samples.limits(link));
        let cancelled = || self.catalog.closing();
        let before = self.account(&executable, false, &cancelled)?;
        let now = self.clock.now();
        if before.auth != Auth::Subscription {
            let _ = samples.clear();
            return Ok(Read {
                snapshot: snapshot(installation, before, None, now),
                limits_problem: None,
                refresh_problem: None,
            });
        }

        let runs = self.status_line.runs();
        if !supports_usage_command(executable.version()) {
            return Ok(if runs {
                self.fallback(installation, before, link, fallback_limits, now, None)
            } else {
                let _ = samples.clear();
                Read {
                    snapshot: snapshot(installation, before, None, now),
                    limits_problem: Some(NoLimits::OlderCli),
                    refresh_problem: None,
                }
            });
        }

        let (Some(sign_in), Some(expected_expires)) = (before.sign_in, before.expires) else {
            let cleared = samples.clear();
            let problem = if runs && cleared.is_err() {
                NoLimits::StorageFailed
            } else {
                NoLimits::SignInUnclear
            };
            return Ok(Read {
                snapshot: snapshot(installation, before, None, now),
                limits_problem: Some(problem),
                refresh_problem: None,
            });
        };

        match self.usage_reading(&executable, expected_expires, &cancelled) {
            Ok((direct, observed)) => {
                // Keep limits only if the sign-in is unchanged after `/usage`.
                let after = match self.account(&executable, false, &cancelled) {
                    Ok(after) => after,
                    Err(AdapterError::Cancelled) => return Err(AdapterError::Cancelled),
                    Err(error) => {
                        return Ok(self.fallback(
                            installation,
                            before,
                            link,
                            fallback_limits,
                            observed,
                            Some(error),
                        ));
                    }
                };
                if after.auth != Auth::Subscription
                    || after.pool != before.pool
                    || after.sign_in != before.sign_in
                    || after.expires != before.expires
                {
                    let _ = samples.clear();
                    return Err(AdapterError::AccountChanged);
                }
                if runs {
                    let _ = self.keep(&before, link, observed);
                } else {
                    let _ = samples.clear();
                }
                let mut before = before;
                if !direct.subscription {
                    before.pool = None;
                }
                let limits = SnapshotLimits {
                    sign_in,
                    folder: self.status_line.folder(),
                    source: Source::Cli,
                    five_hour: direct.five_hour,
                    seven_day: direct.seven_day,
                };
                Ok(Read {
                    snapshot: snapshot(installation, before, Some(limits), observed),
                    limits_problem: None,
                    refresh_problem: None,
                })
            }
            Err(UsageFailure::Cancelled) => Err(AdapterError::Cancelled),
            Err(UsageFailure::ExpiresMismatch) => {
                match self.account(&executable, false, &cancelled) {
                    Err(AdapterError::Cancelled) => return Err(AdapterError::Cancelled),
                    Ok(after)
                        if after.auth != Auth::Subscription
                            || after.pool != before.pool
                            || after.sign_in != before.sign_in
                            || after.expires != before.expires =>
                    {
                        let _ = samples.clear();
                        return Err(AdapterError::AccountChanged);
                    }
                    _ => {}
                }
                Ok(self.fallback(
                    installation,
                    before,
                    link,
                    fallback_limits,
                    self.clock.now(),
                    Some(AdapterError::AccountChanged),
                ))
            }
            Err(UsageFailure::Error(error)) => Ok(self.fallback(
                installation,
                before,
                link,
                fallback_limits,
                self.clock.now(),
                Some(error),
            )),
        }
    }

    fn fallback(
        &self,
        installation: Installation,
        account: Account,
        link: Option<Link>,
        stored: Option<Limits>,
        now: UtcInstant,
        usage_error: Option<AdapterError>,
    ) -> Read {
        if !self.status_line.runs() {
            let _ = self.status_line.samples().clear();
            return Read {
                snapshot: snapshot(installation, account, None, now),
                limits_problem: Some(NoLimits::Unavailable),
                refresh_problem: usage_error,
            };
        }
        let limits = match self.keep(&account, link, now) {
            Ok(link) => stored
                .map(|limits| SnapshotLimits {
                    sign_in: link.sign_in,
                    folder: link.folder,
                    source: Source::StatusLine,
                    five_hour: limits.five_hour.map(Limit::Reported),
                    seven_day: limits.seven_day.map(Limit::Reported),
                })
                .ok_or(NoLimits::Waiting),
            Err(problem) => Err(problem),
        };
        let limits_problem = limits.as_ref().err().copied();
        Read {
            snapshot: snapshot(installation, account, limits.ok(), now),
            limits_problem,
            refresh_problem: None,
        }
    }

    /// Runs `claude -p "/usage"` for subscription limits. Ignores stderr and
    /// discards every part of stdout except the two parsed limits.
    fn usage_reading(
        &self,
        executable: &Executable,
        expected_expires: OffsetDateTime,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(DirectLimits, UtcInstant), UsageFailure> {
        let args: Vec<OsString> = USAGE.iter().map(Into::into).collect();
        let call = Call {
            operation: Operation::ReadAccount,
            args: &args,
            input: b"",
            timeout: Duration::from_secs(15),
            max_output: 256 * 1024,
        };
        let (result, _) = run(executable, &call, cancelled);
        let output = match result {
            Ok(output) => output,
            Err(error) if error.outcome == RunOutcome::Cancelled => {
                return Err(UsageFailure::Cancelled);
            }
            Err(error) => return Err(UsageFailure::Error(unanswered(error.outcome))),
        };
        if output.code != Some(0) {
            return Err(UsageFailure::Error(AdapterError::IncompatibleCli));
        }
        #[derive(Deserialize)]
        struct UsagePayload {
            r#type: String,
            subtype: String,
            is_error: bool,
            num_turns: u32,
            credential_expires_at: Option<String>,
            result: String,
        }
        let Ok(payload) = from_slice::<UsagePayload>(&output.stdout) else {
            return Err(UsageFailure::Error(AdapterError::IncompatibleCli));
        };
        if payload.r#type != "result"
            || payload.subtype != "success"
            || payload.is_error
            || payload.num_turns != 0
        {
            return Err(UsageFailure::Error(AdapterError::IncompatibleCli));
        }
        let Some(expires) = payload
            .credential_expires_at
            .as_deref()
            .and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok())
        else {
            return Err(UsageFailure::Error(AdapterError::IncompatibleCli));
        };
        if expires != expected_expires {
            return Err(UsageFailure::ExpiresMismatch);
        }
        let now = self.clock.now();
        let direct = parse_usage_text(&payload.result, now);
        if direct.five_hour.is_none() && direct.seven_day.is_none() {
            return Err(UsageFailure::Error(AdapterError::UnavailableField));
        }
        Ok((direct, now))
    }

    /// The link when it is still the one for this sign-in. Otherwise delete
    /// the limits and accept only those from sessions that start after now.
    fn keep(
        &self,
        account: &Account,
        link: Option<Link>,
        now: UtcInstant,
    ) -> Result<Link, NoLimits> {
        let samples = self.status_line.samples();
        let runs = self.status_line.runs();
        let Some(sign_in) = account.sign_in.filter(|_| runs) else {
            samples.clear().map_err(|_| NoLimits::StorageFailed)?;
            return Err(if runs {
                NoLimits::SignInUnclear
            } else {
                NoLimits::Unavailable
            });
        };
        let new = Link {
            sign_in,
            folder: self.status_line.folder(),
            since: now.value().unix_timestamp(),
        };
        let same = |link: &Link| {
            // A clock that was set back would block every session.
            (link.sign_in, link.folder) == (new.sign_in, new.folder) && link.since <= new.since
        };
        match link {
            Some(link) if same(&link) => Ok(link),
            old => {
                samples.begin(new).map_err(|_| NoLimits::StorageFailed)?;
                Err(match old {
                    Some(old) if old.sign_in != sign_in => NoLimits::SignInChanged,
                    _ => NoLimits::Waiting,
                })
            }
        }
    }

    fn account(
        &self,
        executable: &Executable,
        isolated: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Outcome<Account> {
        let call = Call {
            operation: Operation::ReadAccount,
            args: if isolated {
                &[
                    "--safe-mode".into(),
                    "--setting-sources".into(),
                    "".into(),
                    "auth".into(),
                    "status".into(),
                    "--json".into(),
                ]
            } else {
                &["auth".into(), "status".into(), "--json".into()]
            },
            input: b"",
            timeout: Duration::from_secs(10),
            max_output: 256 * 1024,
        };
        let (result, _) = run(executable, &call, cancelled);
        let output = result.map_err(|error| unanswered(error.outcome))?;
        let answer: Option<Value> = from_slice(&output.stdout).ok();
        if isolated && let Some(value) = &answer {
            if !value["apiKeySource"].is_null() {
                return Err(AdapterError::NotASubscription);
            }
            if let Some(expires) = value["loginExpiresAt"].as_str()
                && OffsetDateTime::parse(expires, &Rfc3339)
                    .is_ok_and(|end| end <= self.clock.now().value())
            {
                return Err(AdapterError::ExpiredLogin);
            }
        }
        answer
            .and_then(|answer| account(&answer, output.code?))
            .ok_or(AdapterError::IncompatibleCli)
    }
}

impl Claude {
    /// One run of the CLI, for a start or for a queued task. None when it may
    /// have sent and did not end clearly.
    fn once<T>(
        &self,
        operation: Operation,
        request: &Request<'_>,
        read: fn(&Output) -> Option<T>,
    ) -> Outcome<Option<T>> {
        let (permission, eligibility) = self.start_checks();
        let job = operation == Operation::Job;
        if !permission.allows(CLAUDE) || (job && !self.job_permission.allows(CLAUDE)) {
            return Err(AdapterError::Unsupported);
        }
        // The runner strips these. Refuse instead of silently changing routes.
        if env::vars_os().any(|(key, _)| {
            let key = key.to_string_lossy().to_ascii_uppercase();
            key.starts_with("ANTHROPIC_")
                || (key.starts_with("CLAUDE_") && key != "CLAUDE_CONFIG_DIR")
        }) {
            return Err(AdapterError::NotASubscription);
        }
        let _running = self.catalog.enter().ok_or(AdapterError::Cancelled)?;
        let cancelled = || self.catalog.closing() || (request.cancelled)();
        let (cli, installation) = self.catalog.installation(CLAUDE)?;
        let evidence = if self.scheduled {
            crate::scheduled_evidence(CLAUDE, cli.version())
        } else {
            crate::start::evidence(CLAUDE, cli.version(), eligibility.is_some())
        };
        if installation.id != request.installation || evidence == StartEvidence::UntestedVersion {
            return Err(AdapterError::IncompatibleCli);
        }
        if !matches!(evidence, StartEvidence::Verified | StartEvidence::Scheduled) {
            return Err(AdapterError::UnavailableField);
        }
        let _busy = self.status_line.lock();
        if !self.status_line.isolated_start() {
            return Err(AdapterError::NotASubscription);
        }
        let account = self.account(&cli, true, &cancelled)?;
        match account.auth {
            Auth::SignedOut => return Err(AdapterError::ExpiredLogin),
            Auth::Subscription => {}
            _ => return Err(AdapterError::NotASubscription),
        }
        if self.scheduled {
            // The dispatcher just checked the limits. Repeat the account
            // check with the exact settings sources used by print mode.
            if account.pool != Some(request.pool) || account.expires.is_none() {
                return Err(AdapterError::AccountChanged);
            }
        } else {
            let proof = eligibility.ok_or(AdapterError::UnavailableField)?;
            if proof.billing != Billing::Subscription {
                return Err(AdapterError::NotASubscription);
            }
            if account.sign_in != Some(proof.link.sign_in)
                || proof.pool != request.pool
                || self.status_line.folder() != proof.link.folder
                || self.status_line.samples().link() != Some(proof.link)
            {
                return Err(AdapterError::AccountChanged);
            }
            let age = self.clock.now().value() - proof.observed.value();
            if !(time::Duration::ZERO..=time::Duration::seconds(60)).contains(&age) {
                return Err(AdapterError::UnavailableField);
            }
        }
        drop(_busy);
        let args: Vec<_> = PRINT.iter().map(Into::into).collect();
        send(
            &cli.with_permission(permission)
                .with_job_permission(self.job_permission),
            operation,
            &args,
            request,
            &*self.clock,
            &cancelled,
            read,
        )
    }
}

impl Adapter for Claude {
    fn capabilities(&self) -> Capabilities {
        let version = self.catalog.known_version(CLAUDE);
        let report = compatibility(CLAUDE, version.as_deref());
        Capabilities {
            discover: true,
            inspect: report.inspect.may_read(),
            refresh: report.refresh.may_read() && supports_usage_command(version.as_deref()),
            execute: self.scheduled
                && crate::scheduled_evidence(CLAUDE, version.as_deref())
                    == StartEvidence::Scheduled,
            link: true,
        }
    }

    /// The installation in use. The catalog lists the others.
    fn discover(&self) -> Outcome<Vec<Installation>> {
        let _running = self.catalog.enter().ok_or(AdapterError::Cancelled)?;
        Ok(vec![self.catalog.installation(CLAUDE)?.1])
    }

    /// Reads the sign-in and current limits (`/usage`, or status line fallback).
    fn inspect(&self, installation: InstallationId) -> Outcome<Inspection> {
        let read = self.read(Some(installation))?;
        Ok(Inspection {
            snapshot: read.snapshot,
            problem: read.refresh_problem,
        })
    }

    fn refresh(&self, installation: InstallationId, account: AccountRef) -> Outcome<Inspection> {
        let inspection = self.inspect(installation)?;
        if inspection.snapshot.account != Field::Known(account) {
            return Err(AdapterError::AccountChanged);
        }
        Ok(inspection)
    }

    fn execute(&self, request: Request<'_>) -> Outcome<Receipt> {
        let read = |output: &Output| accepted(output).then_some(());
        Ok(receipt(self.once(Operation::Start, &request, read)?))
    }

    fn run_job(&self, request: Request<'_>) -> Outcome<JobAnswer> {
        Ok(answer(self.once(Operation::Job, &request, text_of)?))
    }
}

fn supports_usage_command(version: Option<&str>) -> bool {
    let Some(version) = version else {
        return false;
    };
    let core = version.split('+').next().unwrap_or(version);
    let (numbers, pre) = match core.split_once('-') {
        Some((numbers, pre)) => (numbers, Some(pre)),
        None => (core, None),
    };
    let mut parts = numbers.split('.');
    let (Some(major), Some(minor), Some(patch), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let (Ok(major), Ok(minor), Ok(patch)) = (
        major.parse::<u64>(),
        minor.parse::<u64>(),
        patch.parse::<u64>(),
    ) else {
        return false;
    };
    match (major, minor, patch).cmp(&USAGE_MIN_VERSION) {
        Ordering::Greater => true,
        Ordering::Equal => pre.is_none(),
        Ordering::Less => false,
    }
}

fn parse_usage_text(text: &str, now: UtcInstant) -> DirectLimits {
    let mut five_hour = None;
    let mut seven_day = None;
    let mut saw_five_hour = false;
    let mut saw_seven_day = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with("What's contributing") {
            break;
        }
        if let Some(rest) = line.strip_prefix("Current session:") {
            if saw_five_hour {
                five_hour = None;
            } else {
                saw_five_hour = true;
                five_hour = parse_limit_line(rest, FIVE_HOURS, now);
            }
        } else if let Some(rest) = line.strip_prefix("Current week (all models):") {
            if saw_seven_day {
                seven_day = None;
            } else {
                saw_seven_day = true;
                seven_day = parse_limit_line(rest, WEEK, now);
            }
        }
    }
    DirectLimits {
        subscription: text.trim_start().lines().next()
            == Some("You are currently using your subscription to power your Claude Code usage"),
        five_hour,
        seven_day,
    }
}

fn parse_limit_line(rest: &str, seconds: u32, now: UtcInstant) -> Option<Limit> {
    if matches!(rest.trim(), "0% used" | "No usage yet" | "No usage yet.") {
        return Some(Limit::Empty);
    }
    let parts: Vec<&str> = rest.split('·').map(str::trim).collect();
    let (used_part, reset_part) = match parts.as_slice() {
        [used, reset] => (*used, *reset),
        [used, progress, reset] if !progress.is_empty() => (*used, *reset),
        _ => return None,
    };
    let used = parse_used_percent(used_part)?;
    let resets_at = parse_utc_reset(reset_part, now, seconds)?;
    let sample = Sample {
        used,
        resets_at,
        observed_at: now.value().unix_timestamp(),
    };
    sample.valid(seconds).then_some(Limit::Reported(sample))
}

fn parse_used_percent(text: &str) -> Option<f64> {
    let number = text.strip_suffix("% used")?;
    if number.is_empty()
        || !number.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        || number.starts_with('.')
        || number.ends_with('.')
        || number.matches('.').count() > 1
    {
        return None;
    }
    let used: f64 = number.parse().ok()?;
    Percentage::try_from(used).ok()?;
    Some(used)
}

fn parse_utc_reset(text: &str, now: UtcInstant, seconds: u32) -> Option<i64> {
    let body = text.strip_prefix("resets ")?.strip_suffix(" (UTC)")?;
    let (date_part, time_part) = body.split_once(", ")?;
    let (month_str, day_str) = date_part.split_once(' ')?;
    let month = parse_month(month_str)?;
    let day = parse_plain_u8(day_str, 1, 31)?;
    let (hour, minute) = parse_clock_12h(time_part)?;

    let now_dt = now.value();
    let now_unix = now_dt.unix_timestamp();
    let max_ahead = i64::from(seconds) + DAY;
    for year in [now_dt.year(), now_dt.year().checked_add(1)?] {
        let Ok(date) = Date::from_calendar_date(year, month, day) else {
            continue;
        };
        let Ok(clock) = Time::from_hms(hour, minute, 0) else {
            return None;
        };
        let candidate = date.with_time(clock).assume_utc().unix_timestamp();
        let ahead = candidate - now_unix;
        if (1..=max_ahead).contains(&ahead) {
            return Some(candidate);
        }
    }
    None
}

fn parse_month(text: &str) -> Option<Month> {
    use Month::*;
    Some(match text {
        "Jan" => January,
        "Feb" => February,
        "Mar" => March,
        "Apr" => April,
        "May" => May,
        "Jun" => June,
        "Jul" => July,
        "Aug" => August,
        "Sep" => September,
        "Oct" => October,
        "Nov" => November,
        "Dec" => December,
        _ => return None,
    })
}

fn parse_plain_u8(text: &str, min: u8, max: u8) -> Option<u8> {
    if text.is_empty() || text.starts_with('0') || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value: u8 = text.parse().ok()?;
    (min..=max).contains(&value).then_some(value)
}

fn parse_clock_12h(text: &str) -> Option<(u8, u8)> {
    let (clock, pm) = if let Some(clock) = text.strip_suffix("am") {
        (clock, false)
    } else {
        (text.strip_suffix("pm")?, true)
    };
    let (hour_str, minute) = match clock.split_once(':') {
        Some((hour, min)) => {
            if min.len() != 2 || !min.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let min: u8 = min.parse().ok()?;
            if min >= 60 {
                return None;
            }
            (hour, min)
        }
        None => (clock, 0),
    };
    let hour = parse_plain_u8(hour_str, 1, 12)?;
    let hour24 = match (hour, pm) {
        (12, false) => 0,
        (12, true) => 12,
        (h, false) => h,
        (h, true) => h + 12,
    };
    Some((hour24, minute))
}

/// None when the answer lacks what every known version sends. It can hold
/// more, such as folders and personal data, which is never looked at.
fn account(answer: &Value, code: i32) -> Option<Account> {
    let signed_in = answer["loggedIn"].as_bool()?;
    let method = answer["authMethod"].as_str()?;
    let provider = answer["apiProvider"].as_str();
    if code != i32::from(!signed_in) {
        return None;
    }
    let (auth, billing) = match (signed_in, provider, method) {
        (false, ..) => (Auth::SignedOut, Billing::Unknown),
        (_, Some("bedrock"), _) => (Auth::Bedrock, Billing::Metered),
        // Usage credits can pay as well. Claude Code does not say if they are on.
        (_, Some("firstParty"), "claude.ai") => (Auth::Subscription, Billing::Unknown),
        (_, _, "api_key" | "api_key_helper") => (Auth::ApiKey, Billing::Metered),
        (_, _, "third_party") => (Auth::Other, Billing::Metered),
        _ => (Auth::Other, Billing::Unknown),
    };
    let subscription = auth == Auth::Subscription;
    let expires_text = text(&answer["loginExpiresAt"]).filter(|_| subscription);
    let expires = expires_text
        .as_deref()
        .and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok());
    let sign_in = expires
        .and(expires_text)
        .map(|at| local_id(CLAUDE, &["sign-in", method, &at]));
    // Expiry changes when the login renews. Bind the schedule to both the
    // signed-in user and the organization, never to a plan or an expiry.
    let email = text(&answer["email"]).filter(|_| subscription);
    let pool = (|| {
        let email = email.as_deref()?;
        let org = Uuid::parse_str(answer["orgId"].as_str()?).ok()?;
        if org.is_nil()
            || answer["storedLoginOrganizationUuid"] != answer["orgId"]
            || !answer["apiKeySource"].is_null()
            || !email.contains('@')
            || expires.is_none()
        {
            return None;
        }
        let org = org.to_string();
        Some(PoolId {
            account: AccountRef {
                billing_account: AccountId(local_id(CLAUDE, &["account", &org, email])),
                workspace: WorkspaceId(local_id(CLAUDE, &["workspace", &org])),
            },
            allowance: AllowanceId(local_id(CLAUDE, &["subscription", &org, email])),
        })
    })();
    Some(Account {
        pool,
        label: pool.and_then(|_| crate::codex::masked(email.as_deref()?)),
        auth,
        billing,
        // Not documented, so it may be missing.
        plan: text(&answer["subscriptionType"]).filter(|_| subscription),
        sign_in,
        expires,
    })
}

fn snapshot(
    installation: Installation,
    account: Account,
    limits: Option<SnapshotLimits>,
    now: UtcInstant,
) -> Snapshot {
    let missing = match account.auth {
        Auth::SignedOut => Missing::SignedOut,
        Auth::Subscription => Missing::NotReported,
        _ => Missing::NotApplicable,
    };
    let version = match &installation.cli_version {
        Field::Known(version) => Some(version.as_str()),
        Field::Missing(_) => None,
    };
    let confirmed = account
        .pool
        .filter(|_| limits.as_ref().is_some_and(|l| l.source == Source::Cli));
    let pool = limits.map(|limits| {
        let allowance = confirmed.map_or_else(
            || {
                local_id(
                    CLAUDE,
                    &[
                        "unresolved",
                        &limits.sign_in.to_string(),
                        &limits.folder.to_string(),
                    ],
                )
            },
            |pool| pool.allowance.0,
        );
        let meters: Vec<Meter> = [
            ("five_hour", limits.five_hour, FIVE_HOURS),
            ("seven_day", limits.seven_day, WEEK),
        ]
        .into_iter()
        .filter_map(|(name, sample, seconds)| {
            let id = local_id(CLAUDE, &["meter", &allowance.to_string(), name]);
            meter(MeterId(id), limits.source, sample?, seconds, version, now)
        })
        .collect();
        Pool {
            allowance: AllowanceId(allowance),
            identity: if confirmed.is_some() {
                Identity::Verified
            } else {
                Identity::Unresolved
            },
            meters: if meters.is_empty() {
                Field::Missing(Missing::NotReported)
            } else {
                Field::Known(meters)
            },
        }
    });
    Snapshot {
        version: Version::V1,
        installation,
        source: Field::Known(Source::Cli),
        observed_at: Field::Known(now),
        account: confirmed.map_or(
            Field::Missing(match account.auth {
                Auth::SignedOut => Missing::SignedOut,
                _ => Missing::NotReported,
            }),
            |pool| Field::Known(pool.account),
        ),
        label: account.label.map_or(Field::Missing(missing), Field::Known),
        plan: account.plan.map_or(Field::Missing(missing), Field::Known),
        auth: Field::Known(account.auth),
        billing: Field::Known(account.billing),
        pools: pool.map_or(Field::Missing(missing), |pool| Field::Known(vec![pool])),
    }
}

/// The file could have been changed, so its values are checked again.
fn meter(
    id: MeterId,
    source: Source,
    limit: Limit,
    seconds: u32,
    version: Option<&str>,
    now: UtcInstant,
) -> Option<Meter> {
    let instant = |unix| utc(OffsetDateTime::from_unix_timestamp(unix).ok()?);
    let (used, observed, reset_at, freshness) = match limit {
        Limit::Empty => (
            0.0,
            now,
            Field::Missing(Missing::NotReported),
            Freshness::Fresh,
        ),
        Limit::Reported(sample) => {
            if !sample.valid(seconds) {
                return None;
            }
            let stamp = now.value().unix_timestamp();
            let freshness = if sample.resets_at <= stamp {
                Freshness::Stale(Missing::Expired)
            } else if sample.observed_at > stamp {
                Freshness::Stale(Missing::Unverified)
            } else if stamp - sample.observed_at > FRESH {
                Freshness::Stale(Missing::NotReported)
            } else {
                Freshness::Fresh
            };
            (
                sample.used,
                instant(sample.observed_at)?,
                Field::Known(instant(sample.resets_at)?),
                freshness,
            )
        }
    };
    Some(Meter {
        id,
        source: Field::Known(source),
        observed_at: Field::Known(observed),
        freshness,
        period: Field::Known(if seconds == WEEK {
            Period::Weekly
        } else {
            Period::Short
        }),
        scope: Field::Known(Scope::Account),
        rule: Field::Known(claude_rule(version, seconds)),
        duration_seconds: Field::Known(NonZeroU32::new(seconds)?),
        reset_at,
        reading: Field::Known(Reading {
            usage: Usage::Percentage {
                used: Percentage::try_from(used).ok()?,
                native: Field::Missing(Missing::NotReported),
            },
            // A limit is also left out when no period runs, for example after
            // its reset. Neither case says so.
            window: Window::Unknown,
        }),
    })
}

/// Ignore the response text and token counts. Neither proves a new window.
fn accepted(output: &Output) -> bool {
    #[derive(serde::Deserialize)]
    struct ResultLine {
        r#type: String,
        subtype: String,
        is_error: bool,
        num_turns: u32,
        stop_reason: String,
        api_error_status: Option<u32>,
    }
    output.code == Some(0)
        && from_slice::<ResultLine>(&output.stdout).is_ok_and(|line| {
            line.r#type == "result"
                && line.subtype == "success"
                && !line.is_error
                && line.num_turns == 1
                && line.stop_reason == "end_turn"
                && line.api_error_status.is_none()
        })
}

/// The answer to a queued task, only from a clear success.
fn text_of(output: &Output) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Text {
        result: String,
    }
    let line = accepted(output).then(|| from_slice::<Text>(&output.stdout));
    Some(line?.ok()?.result)
}
