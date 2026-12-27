//! Reads which providers are set up in OpenCode.
//!
//! `opencode auth list` shows configuration only. One key lists both OpenCode
//! Go and OpenCode's pay-as-you-go service, with or without a subscription.
//! No command reports the plan, its limits or what pays after a limit, so
//! nothing here is ever tied to an account. Source: `docs/providers`.
use crate::{
    catalog::Catalog,
    check::{Answer, Checked, unanswered},
    compatibility::compatibility,
    launch::Executable,
    process::{Call, Operation, Output, run},
    start,
    values::{local_id, plain},
};
use mms_domain::{
    AccountRef, AllowanceId, Auth, Billing, Field, Freshness, Installation, InstallationId,
    JobPermission, Meter, MeterId, Missing, Percentage, Period, Permission, PoolId, ProviderId,
    Reading, Rule, Scope, Snapshot, Source, StartEvidence, Usage, UtcInstant, Version, Window,
    adapter::{
        Adapter, AdapterError, Capabilities, Inspection, JobAnswer, Outcome, Receipt, Request,
        WallClock,
    },
};
use serde::Serialize;
use serde_json::Value;
use std::{
    env, fs,
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const OPEN_CODE: ProviderId = ProviderId::OpenCode;

/// What is set up in OpenCode, which is all there is to show in place of
/// limits. It proves no subscription.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Listed {
    pub go: bool,
    /// OpenCode's own pay-as-you-go service.
    pub zen: bool,
    /// Names of other providers, as OpenCode shows them.
    pub others: Vec<String>,
}

const RUN: &[&str] = &[
    "run",
    "--format",
    "json",
    "--model",
    "opencode-go/kimi-k3",
    "--pure",
    "--title",
    "MilkMySub",
];

pub(crate) const START_ENV: &[(&str, &str)] = &[
    (
        "OPENCODE_CONFIG_CONTENT",
        r#"{"agent":{"build":{"steps":1}},"permission":{"*":"deny"},"share":"disabled","autoupdate":false}"#,
    ),
    ("OPENCODE_DB", ":memory:"),
    ("OPENCODE_DISABLE_AUTOUPDATE", "1"),
    ("OPENCODE_DISABLE_MODELS_FETCH", "1"),
    ("OPENCODE_DISABLE_DEFAULT_PLUGINS", "1"),
    ("OPENCODE_DISABLE_CLAUDE_CODE", "1"),
    ("OPENCODE_DISABLE_PROJECT_CONFIG", "1"),
    ("OPENCODE_DISABLE_EXTERNAL_SKILLS", "1"),
    ("OPENCODE_DISABLE_AUTOCOMPACT", "1"),
];

// No CLI operation supplies this proof today. In addition to O1–O3, a
// single request and isolation from managed and remote policy are required.
struct Eligibility {
    pool: PoolId,
    billing: Billing,
    observed: UtcInstant,
    home: PathBuf,
}

pub struct OpenCode {
    /// `JobPermission::of`, except for a fake CLI.
    job_permission: JobPermission,
    #[cfg(debug_assertions)]
    fixture: Option<(Permission, Option<Eligibility>)>,
    catalog: Arc<Catalog>,
    clock: Arc<dyn WallClock>,
}

impl OpenCode {
    pub fn new(catalog: Arc<Catalog>, clock: Arc<dyn WallClock>) -> Self {
        Self {
            job_permission: JobPermission::of(OPEN_CODE),
            catalog,
            clock,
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

    #[cfg(debug_assertions)]
    pub fn with_fake_start(
        mut self,
        permission: Permission,
        proof: Option<(PoolId, Billing, PathBuf)>,
    ) -> Self {
        self.fixture = Some((
            permission,
            proof.map(|(pool, billing, home)| Eligibility {
                pool,
                billing,
                home,
                observed: self.clock.now(),
            }),
        ));
        self
    }

    fn start_checks(&self) -> (Permission, Option<&Eligibility>) {
        #[cfg(debug_assertions)]
        if let Some((permission, proof)) = &self.fixture {
            return (*permission, proof.as_ref());
        }
        (Permission::of(OPEN_CODE), None)
    }

    /// Read the CLI in use now, for the window.
    pub fn check(&self) -> Checked<Listed> {
        let answer = match self.catalog.executable(OPEN_CODE) {
            Err(reason) => Answer::NoCli(reason),
            Ok(_) => match self.read(None) {
                Err(error) => Answer::Failed(error),
                Ok((snapshot, listed)) => Answer::Read {
                    snapshot: snapshot.into(),
                    limits_problem: Some(listed).filter(|listed| *listed != Listed::default()),
                },
            },
        };
        let version = self.catalog.known_version(OPEN_CODE);
        let report = compatibility(OPEN_CODE, version.as_deref());
        Checked {
            sign_in: report.inspect,
            limits: report.refresh,
            version,
            answer,
        }
    }

    fn read(&self, id: Option<InstallationId>) -> Outcome<(Snapshot, Listed)> {
        let _running = self.catalog.enter().ok_or(AdapterError::Cancelled)?;
        let (executable, installation) = self.catalog.installation(OPEN_CODE)?;
        if id.is_some_and(|id| id != installation.id) {
            return Err(AdapterError::IncompatibleCli);
        }
        let listed = providers(&executable, false, &|| self.catalog.closing())?;
        Ok((snapshot(installation, &listed, self.clock.now()), listed))
    }
}

fn providers(
    executable: &Executable,
    for_start: bool,
    cancelled: &dyn Fn() -> bool,
) -> Outcome<Listed> {
    // Version 2 prints another layout and has JSON, which version 1 rejects.
    // Without `--standalone` it leaves a server running after the answer.
    let major = executable.version().and_then(|v| v.split('.').next());
    let json = major
        .and_then(|n| n.parse().ok())
        .is_some_and(|n: u32| n >= 2);
    if json && for_start {
        return Err(AdapterError::IncompatibleCli);
    }
    let args: &[&str] = if json {
        &["auth", "list", "--format", "json", "--standalone"]
    } else {
        &["auth", "list"]
    };
    let args: Vec<_> = args.iter().map(Into::into).collect();
    let call = Call {
        operation: Operation::ReadAccount,
        args: &args,
        input: b"",
        timeout: Duration::from_secs(10),
        max_output: 256 * 1024,
    };
    let (result, _) = run(executable, &call, cancelled);
    let output = result.map_err(|error| unanswered(error.outcome))?;
    let listed = Some(output)
        .filter(|output| output.code == Some(0))
        .and_then(|output| {
            if json {
                return listed_json(&output.stdout);
            }
            listed(std::str::from_utf8(&output.stdout).ok()?, for_start)
        })
        .ok_or(AdapterError::IncompatibleCli)?;
    Ok(listed)
}

impl OpenCode {
    /// One run of the CLI, for a start or for a queued task. None when it may
    /// have sent and did not end clearly.
    fn once<T>(
        &self,
        operation: Operation,
        request: &Request<'_>,
        read: fn(&Output) -> Option<T>,
    ) -> Outcome<Option<T>> {
        let (permission, proof) = self.start_checks();
        let job = operation == Operation::Job;
        if !permission.allows(OPEN_CODE) || (job && !self.job_permission.allows(OPEN_CODE)) {
            return Err(AdapterError::Unsupported);
        }
        if env::vars_os().any(|(name, _)| {
            let key = name.to_string_lossy().to_ascii_uppercase();
            ["OPENCODE_", "ANTHROPIC_", "OPENAI_", "AZURE_OPENAI_"]
                .iter()
                .any(|prefix| key.starts_with(prefix))
                || key.ends_with("_API_KEY")
                || matches!(
                    key.as_str(),
                    "HTTP_PROXY" | "HTTPS_PROXY" | "ALL_PROXY" | "NODE_EXTRA_CA_CERTS"
                )
        }) {
            return Err(AdapterError::NotASubscription);
        }
        let _running = self.catalog.enter().ok_or(AdapterError::Cancelled)?;
        let cancelled = || self.catalog.closing() || (request.cancelled)();
        let (cli, installation) = self.catalog.installation(OPEN_CODE)?;
        let evidence = start::evidence(OPEN_CODE, cli.version(), proof.is_some());
        if installation.id != request.installation || evidence == StartEvidence::UntestedVersion {
            return Err(AdapterError::IncompatibleCli);
        }
        if evidence != StartEvidence::Verified {
            return Err(AdapterError::UnavailableField);
        }
        let proof = proof.ok_or(AdapterError::UnavailableField)?;
        if proof.billing != Billing::Subscription
            || !ordinary_settings(&proof.home.join(".config/opencode"))
            || !ordinary_settings(&proof.home.join(".opencode"))
        {
            return Err(AdapterError::NotASubscription);
        }
        if proof.pool != request.pool {
            return Err(AdapterError::AccountChanged);
        }
        let route = providers(&cli, true, &cancelled)?;
        if !route.go || route.zen || !route.others.is_empty() {
            return Err(AdapterError::NotASubscription);
        }
        let age = self.clock.now().value() - proof.observed.value();
        if !(time::Duration::ZERO..=time::Duration::seconds(60)).contains(&age) {
            return Err(AdapterError::UnavailableField);
        }
        let args: Vec<_> = RUN.iter().map(Into::into).collect();
        start::send(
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

impl Adapter for OpenCode {
    fn capabilities(&self) -> Capabilities {
        let report = compatibility(OPEN_CODE, self.catalog.known_version(OPEN_CODE).as_deref());
        Capabilities {
            discover: true,
            inspect: report.inspect.may_read(),
            refresh: report.refresh.may_read(),
            execute: false,
            link: false,
        }
    }

    /// The installation in use. The catalog lists the others.
    fn discover(&self) -> Outcome<Vec<Installation>> {
        let _running = self.catalog.enter().ok_or(AdapterError::Cancelled)?;
        Ok(vec![self.catalog.installation(OPEN_CODE)?.1])
    }

    fn inspect(&self, installation: InstallationId) -> Outcome<Inspection> {
        Ok(self.read(Some(installation))?.0.into())
    }

    fn refresh(&self, _: InstallationId, _: AccountRef) -> Outcome<Inspection> {
        Err(AdapterError::Unsupported)
    }

    fn execute(&self, request: Request<'_>) -> Outcome<Receipt> {
        let read = |output: &Output| accepted(output).then_some(());
        Ok(start::receipt(self.once(
            Operation::Start,
            &request,
            read,
        )?))
    }

    fn run_job(&self, request: Request<'_>) -> Outcome<JobAnswer> {
        Ok(start::answer(self.once(
            Operation::Job,
            &request,
            text_of,
        )?))
    }
}

/// Reads the styled list. Each block ends with a count, which has to match,
/// so a changed layout is an unknown answer and not a shorter list. The key's
/// location or kind has to follow the name in another style. It is left out,
/// and without that style nobody can tell where the name ends.
fn listed(output: &str, for_start: bool) -> Option<Listed> {
    let mut listed = Listed::default();
    let (mut names, mut stored) = (0, false);
    for line in output.lines() {
        let mut parts = unstyled(line);
        let Some(first) = parts.next() else {
            continue;
        };
        let mut chars = first.chars();
        let symbol = chars.next()?;
        // Plain symbols stand in on terminals without Unicode.
        match symbol {
            '●' | '•' => {
                let name = Some(chars.as_str().trim()).filter(|name| !name.is_empty());
                let name = plain(name.or_else(|| parts.next())?)?;
                let kind = parts.next()?;
                if for_start && (kind != "api" || parts.next().is_some()) {
                    return None;
                }
                names += 1;
                match name.as_str() {
                    "OpenCode Go" => listed.go = true,
                    "OpenCode" | "OpenCode Zen" => listed.zen = true,
                    _ if listed.others.contains(&name) => {}
                    _ => listed.others.push(name),
                }
            }
            '└' | '—' => {
                let (count, kind) = chars.as_str().trim().split_once(' ')?;
                if for_start
                    && (stored || names != 1 || !matches!(kind, "credential" | "credentials"))
                {
                    return None;
                }
                stored |= kind.starts_with("credential");
                if count.parse() != Ok(names) {
                    return None;
                }
                names = 0;
            }
            _ => {}
        }
    }
    (stored && names == 0).then_some(listed)
}

/// Reads the list of version 2. IDs tell OpenCode's own services apart, because
/// their names have changed. Of the connections only their presence counts.
fn listed_json(output: &[u8]) -> Option<Listed> {
    let mut listed = Listed::default();
    for item in serde_json::from_slice::<Vec<Value>>(output).ok()? {
        let name = plain(item["name"].as_str()?)?;
        if item["connections"].as_array()?.is_empty() {
            continue;
        }
        match item["id"].as_str()? {
            "opencode-go" => listed.go = true,
            "opencode" => listed.zen = true,
            _ if listed.others.contains(&name) => {}
            _ => listed.others.push(name),
        }
    }
    Some(listed)
}

/// The texts between the style codes, without the empty ones.
fn unstyled(line: &str) -> impl Iterator<Item = &str> {
    line.split('\x1b')
        .enumerate()
        .map(|(i, part)| match part.strip_prefix('[') {
            Some(code) if i > 0 => code
                .split_once(|c: char| c.is_ascii_alphabetic())
                .map_or("", |(_, text)| text),
            _ => part,
        })
        .map(str::trim)
        .filter(|part| !part.is_empty())
}

fn snapshot(installation: Installation, listed: &Listed, now: UtcInstant) -> Snapshot {
    let (auth, missing) = if *listed == Listed::default() {
        (Auth::SignedOut, Missing::SignedOut)
    } else if listed.go {
        (Auth::Other, Missing::Unsupported)
    } else {
        (Auth::Other, Missing::NotApplicable)
    };
    Snapshot {
        version: Version::V1,
        installation,
        source: Field::Known(Source::Cli),
        observed_at: Field::Known(now),
        account: Field::Missing(missing),
        label: Field::Missing(missing),
        plan: Field::Missing(missing),
        auth: Field::Known(auth),
        // Even with Go, the prepaid balance can pay after a limit.
        billing: Field::Known(Billing::Unknown),
        pools: Field::Missing(missing),
    }
}

/// Maps the usage answer that OpenCode documents for Go. The app never asks
/// for it, because that takes the user's key and no command returns it. This
/// is ready for a CLI that does.
pub fn go_meters(answer: &Value, allowance: AllowanceId, now: UtcInstant) -> Vec<Meter> {
    [
        ("rolling", Period::Short, Rule::FirstUse, Some(5 * 60 * 60)),
        (
            "weekly",
            Period::Weekly,
            Rule::Fixed,
            Some(7 * 24 * 60 * 60),
        ),
        ("monthly", Period::Monthly, Rule::Fixed, None),
    ]
    .into_iter()
    .filter_map(|(name, period, rule, seconds)| {
        let window = &answer["usage"][name];
        let used = Percentage::try_from(window["percent"].as_f64()?).ok()?;
        let reset_at = UtcInstant::try_from(window["resetsAt"].as_str()?.to_owned()).ok()?;
        let id = local_id(OPEN_CODE, &["meter", &allowance.0.to_string(), name]);
        Some(Meter {
            id: MeterId(id),
            source: Field::Known(Source::Cli),
            observed_at: Field::Known(now),
            freshness: if reset_at.value() <= now.value() {
                Freshness::Stale(Missing::Expired)
            } else {
                Freshness::Fresh
            },
            period: Field::Known(period),
            // On Go Teams every member has their own limits.
            scope: Field::Known(Scope::Account),
            rule: Field::Known(rule),
            duration_seconds: seconds
                .and_then(NonZeroU32::new)
                .map_or(Field::Missing(Missing::NotReported), Field::Known),
            reset_at: Field::Known(reset_at),
            reading: Field::Known(Reading {
                usage: Usage::Percentage {
                    used,
                    native: Field::Missing(Missing::NotReported),
                },
                // Before the first use the rolling reset is always five hours
                // from now. That is a hint, and no field says it outright.
                window: if window["status"] == "rate-limited" {
                    Window::Exhausted
                } else {
                    Window::Unknown
                },
            }),
        })
    })
    .collect()
}

// Even though the run gets a private config folder, don't silently replace
// an intended gateway, credential source, permission policy or provider.
fn ordinary_settings(folder: &Path) -> bool {
    ["config.json", "opencode.json", "opencode.jsonc"]
        .iter()
        .all(|name| {
            let file = folder.join(name);
            match fs::symlink_metadata(&file) {
                Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
                Ok(info) if info.is_file() && info.len() <= 256 * 1024 => (),
                _ => return false,
            }
            let Ok(bytes) = fs::read(file) else {
                return false;
            };
            let Ok(Value::Object(settings)) = serde_json::from_slice(&bytes) else {
                return false;
            };
            settings.iter().all(|(key, value)| match key.as_str() {
                "$schema" => value == "https://opencode.ai/config.json",
                "model" | "username" | "logLevel" => {
                    value.as_str().is_some_and(|s| !s.contains('{'))
                }
                "autoupdate" => value.is_boolean(),
                "share" => matches!(value.as_str(), Some("manual" | "disabled")),
                _ => false,
            })
        })
}

// Only the single, complete JSON event sequence observed on 1.19.6.
// A successful exit alone can include an error or a refused tool call.
fn accepted(output: &Output) -> bool {
    if output.code != Some(0) || !output.stderr.is_empty() {
        return false;
    }
    let Ok(text) = std::str::from_utf8(&output.stdout) else {
        return false;
    };
    let mut lines = text.lines();
    let mut session = None;
    let mut message = None;
    for (event, part) in [
        ("step_start", "step-start"),
        ("text", "text"),
        ("step_finish", "step-finish"),
    ] {
        let Some(line) = lines.next() else {
            return false;
        };
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return false;
        };
        let data = &value["part"];
        let (Some(s), Some(m)) = (value["sessionID"].as_str(), data["messageID"].as_str()) else {
            return false;
        };
        if s.is_empty()
            || m.is_empty()
            || data["sessionID"] != s
            || session.get_or_insert_with(|| s.to_owned()) != s
            || message.get_or_insert_with(|| m.to_owned()) != m
            || value["type"] != event
            || data["type"] != part
            || value.get("error").is_some()
            || (part == "text" && data["text"].as_str().is_none_or(str::is_empty))
            || (part == "step-finish" && data["reason"] != "stop")
        {
            return false;
        }
    }
    lines.next().is_none()
}

/// The answer to a queued task. `accepted` has checked that it is on the second
/// line and that nothing else happened.
fn text_of(output: &Output) -> Option<String> {
    let line = accepted(output).then(|| output.stdout.split(|b| *b == b'\n').nth(1))??;
    let value: Value = serde_json::from_slice(line).ok()?;
    value["part"]["text"].as_str().map(Into::into)
}
