//! Reads the Claude Code sign-in, and limits that its status line passed on.
//!
//! `claude auth status` reads local state. No command reads the limits, and
//! the app never sends a message to get them. Claude Code does not say which
//! account a limit belongs to, so limits stay unresolved, and all of them are
//! dropped as soon as the sign-in differs from the one they were kept for.
use crate::{
    catalog::Catalog,
    check::{Answer, Checked, unanswered},
    clock::utc,
    compatibility::{claude_rule, compatibility},
    launch::Executable,
    process::{Call, Operation, Output, run},
    samples::{FIVE_HOURS, Limits, Link, Sample, WEEK},
    start::{answer, receipt, send},
    status_line::StatusLine,
    values::{local_id, text},
};
use mms_domain::{
    AccountRef, AllowanceId, Auth, Billing, Field, Freshness, Identity, Installation,
    InstallationId, JobPermission, Meter, MeterId, Missing, Percentage, Period, Permission, Pool,
    PoolId, ProviderId, Reading, Scope, Snapshot, Source, StartEvidence, Usage, UtcInstant,
    Version, Window,
    adapter::{
        Adapter, AdapterError, Capabilities, Inspection, JobAnswer, Outcome, Receipt, Request,
        WallClock,
    },
};
use serde::Serialize;
use serde_json::{Value, from_slice};
use std::{env, num::NonZeroU32, sync::Arc, time::Duration};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

const CLAUDE: ProviderId = ProviderId::ClaudeCode;
/// A sample older than this is shown as old. Other apps use the same limits.
const FRESH: i64 = 60 * 60;

/// Why a subscription has no limits to show.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoLimits {
    /// The status line does not run the helper.
    NotSetUp,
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
/// status. A passive sample cannot establish any of these facts (C2, C3).
#[derive(Clone, Copy)]
struct Eligibility {
    link: Link,
    pool: PoolId,
    billing: Billing,
    observed: UtcInstant,
}

pub struct Claude {
    /// `JobPermission::of`, except for a fake CLI.
    job_permission: JobPermission,
    catalog: Arc<Catalog>,
    clock: Arc<dyn WallClock>,
    status_line: StatusLine,
    #[cfg(debug_assertions)]
    fixture: Option<(Permission, Option<Eligibility>)>,
}

struct Account {
    auth: Auth,
    billing: Billing,
    plan: Option<String>,
    /// Differs after every sign-in. Only for a subscription.
    sign_in: Option<Uuid>,
}

impl Claude {
    pub fn new(catalog: Arc<Catalog>, clock: Arc<dyn WallClock>, status_line: StatusLine) -> Self {
        Self {
            job_permission: JobPermission::of(CLAUDE),
            catalog,
            clock,
            status_line,
            #[cfg(debug_assertions)]
            fixture: None,
        }
    }

    /// For tests with a fake CLI. The app itself has no permission to pass
    /// that would allow anything.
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
                Ok((snapshot, limits_problem)) => Answer::Read {
                    snapshot: snapshot.into(),
                    limits_problem,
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

    fn read(&self, id: Option<InstallationId>) -> Outcome<(Snapshot, Option<NoLimits>)> {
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
        let limits = link.and_then(|link| samples.limits(link));
        let account = self.account(&executable, false, &|| self.catalog.closing())?;
        let now = self.clock.now();
        let limits = match self.keep(&account, link, now) {
            Ok(link) => limits.map(|limits| (link, limits)).ok_or(NoLimits::Waiting),
            Err(problem) => Err(problem),
        };
        let problem = limits.as_ref().err().copied();
        let problem = problem.filter(|_| account.auth == Auth::Subscription);
        Ok((snapshot(installation, account, limits.ok(), now), problem))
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
                NoLimits::NotSetUp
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
        let evidence = crate::start::evidence(CLAUDE, cli.version(), eligibility.is_some());
        if installation.id != request.installation || evidence == StartEvidence::UntestedVersion {
            return Err(AdapterError::IncompatibleCli);
        }
        if evidence != StartEvidence::Verified {
            return Err(AdapterError::UnavailableField);
        }
        let _busy = self.status_line.lock();
        if !self.status_line.isolated_start() {
            return Err(AdapterError::NotASubscription);
        }
        let proof = eligibility.ok_or(AdapterError::UnavailableField)?;
        if proof.billing != Billing::Subscription {
            return Err(AdapterError::NotASubscription);
        }
        let account = self.account(&cli, true, &cancelled)?;
        match account.auth {
            Auth::SignedOut => return Err(AdapterError::ExpiredLogin),
            Auth::Subscription => {}
            _ => return Err(AdapterError::NotASubscription),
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
        let report = compatibility(CLAUDE, self.catalog.known_version(CLAUDE).as_deref());
        Capabilities {
            discover: true,
            inspect: report.inspect.may_read(),
            refresh: report.refresh.may_read(),
            execute: false,
            link: true,
        }
    }

    /// The installation in use. The catalog lists the others.
    fn discover(&self) -> Outcome<Vec<Installation>> {
        let _running = self.catalog.enter().ok_or(AdapterError::Cancelled)?;
        Ok(vec![self.catalog.installation(CLAUDE)?.1])
    }

    /// Includes the limits that a session passed on last.
    fn inspect(&self, installation: InstallationId) -> Outcome<Inspection> {
        Ok(self.read(Some(installation))?.0.into())
    }

    /// Only a session gets new limits, and the app never starts one.
    fn refresh(&self, _: InstallationId, _: AccountRef) -> Outcome<Inspection> {
        Err(AdapterError::Unsupported)
    }

    fn execute(&self, request: Request<'_>) -> Outcome<Receipt> {
        let read = |output: &Output| accepted(output).then_some(());
        Ok(receipt(self.once(Operation::Start, &request, read)?))
    }

    fn run_job(&self, request: Request<'_>) -> Outcome<JobAnswer> {
        Ok(answer(self.once(Operation::Job, &request, text_of)?))
    }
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
    let expires = text(&answer["loginExpiresAt"])
        .filter(|at| subscription && OffsetDateTime::parse(at, &Rfc3339).is_ok());
    Some(Account {
        auth,
        billing,
        // Not documented, so it may be missing.
        plan: text(&answer["subscriptionType"]).filter(|_| subscription),
        sign_in: expires.map(|at| local_id(CLAUDE, &["sign-in", method, &at])),
    })
}

fn snapshot(
    installation: Installation,
    account: Account,
    limits: Option<(Link, Limits)>,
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
    let pool = limits.map(|(link, limits)| {
        let allowance = local_id(
            CLAUDE,
            &[
                "unresolved",
                &link.sign_in.to_string(),
                &link.folder.to_string(),
            ],
        );
        let meters: Vec<Meter> = [
            ("five_hour", limits.five_hour, FIVE_HOURS),
            ("seven_day", limits.seven_day, WEEK),
        ]
        .into_iter()
        .filter_map(|(name, sample, seconds)| {
            let id = local_id(CLAUDE, &["meter", &allowance.to_string(), name]);
            meter(MeterId(id), sample?, seconds, version, now)
        })
        .collect();
        Pool {
            allowance: AllowanceId(allowance),
            identity: Identity::Unresolved,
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
        // Nothing documented identifies it, and an address or a plan does not.
        account: Field::Missing(match account.auth {
            Auth::SignedOut => Missing::SignedOut,
            _ => Missing::NotReported,
        }),
        label: Field::Missing(missing),
        plan: account.plan.map_or(Field::Missing(missing), Field::Known),
        auth: Field::Known(account.auth),
        billing: Field::Known(account.billing),
        pools: pool.map_or(Field::Missing(missing), |pool| Field::Known(vec![pool])),
    }
}

/// The file could have been changed, so its values are checked again.
fn meter(
    id: MeterId,
    sample: Sample,
    seconds: u32,
    version: Option<&str>,
    now: UtcInstant,
) -> Option<Meter> {
    if !sample.valid(seconds) {
        return None;
    }
    let instant = |unix| utc(OffsetDateTime::from_unix_timestamp(unix).ok()?);
    let now = now.value().unix_timestamp();
    Some(Meter {
        id,
        source: Field::Known(Source::StatusLine),
        observed_at: Field::Known(instant(sample.observed_at)?),
        freshness: if sample.resets_at <= now {
            Freshness::Stale(Missing::Expired)
        } else if sample.observed_at > now {
            Freshness::Stale(Missing::Unverified)
        } else if now - sample.observed_at > FRESH {
            Freshness::Stale(Missing::NotReported)
        } else {
            Freshness::Fresh
        },
        period: Field::Known(if seconds == WEEK {
            Period::Weekly
        } else {
            Period::Short
        }),
        scope: Field::Known(Scope::Account),
        rule: Field::Known(claude_rule(version, seconds)),
        duration_seconds: Field::Known(NonZeroU32::new(seconds)?),
        reset_at: Field::Known(instant(sample.resets_at)?),
        reading: Field::Known(Reading {
            usage: Usage::Percentage {
                used: Percentage::try_from(sample.used).ok()?,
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
