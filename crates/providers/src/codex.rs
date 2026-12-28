//! Reads the Codex account and its limits through `codex app-server`.
//!
//! Each reading starts its own server, so it uses the current sign-in and
//! leaves nothing running. Only [`METHODS`] are ever requested.
//!
//! A start is one `codex exec`, and so is a queued task. They require separate permissions, see
//! [`Permission::scheduled`] and [`JobPermission::of`].
use crate::{
    catalog::Catalog,
    check::{Answer, Checked, unanswered},
    clock::utc,
    compatibility::{codex_rule, compatibility},
    launch::Executable,
    process::{Operation, Outcome as Ended, Output, Session},
    start::{answer, receipt, send},
    values::text,
};
use mms_domain::{
    AccountId, AccountRef, AllowanceId, Auth, Billing, Field, Freshness, Identity, Installation,
    InstallationId, JobPermission, Meter, MeterId, Missing, Percentage, Period, Permission, Pool,
    ProviderId, Reading, Rule, Scope, Snapshot, Source, StartEvidence, Usage, UtcInstant, Version,
    Window, WorkspaceId,
    adapter::{
        Adapter, AdapterError, Capabilities, Inspection, JobAnswer, Outcome, Receipt, Request,
        WallClock,
    },
};
use serde_json::{Map, Value, json};
use std::{
    env,
    ffi::OsString,
    fs, io,
    num::NonZeroU32,
    path::Path,
    sync::Arc,
    thread::sleep,
    time::{Duration, Instant},
};
use time::OffsetDateTime;
use uuid::Uuid;

/// None of these starts a thread, a turn or a login.
const METHODS: [&str; 5] = [
    "initialize",
    "account/read",
    "account/rateLimits/read",
    // Only before a start.
    "config/read",
    "configRequirements/read",
];
/// Waits before each new attempt, after a server that exits or is overloaded.
const RETRIES: [Duration; 2] = [Duration::from_millis(250), Duration::from_secs(1)];
/// How often one server may report a change before the reading is given up.
const ROUNDS: usize = 3;
const MAX_LINE: usize = 1024 * 1024;
const OVERLOADED: i64 = -32001;
const NO_METHOD: i64 = -32601;
const BAD_PARAMS: i64 = -32602;
const DAY: i64 = 24 * 60 * 60;
/// The group for ordinary Codex use. Other groups cover single models.
const MAIN: &str = "codex";
/// How far the clocks of this computer and OpenAI may differ.
const SKEW: i64 = 5 * 60;

/// One request that keeps nothing and ignores the user's configuration.
/// Hooks, plugins, tools and the like are on unless they are switched off by
/// name. The tested version rejects a name it does not know, before it sends.
/// What each one does was observed: `docs/providers/codex.md`.
const EXEC: &[&str] = &[
    "exec",
    "--ephemeral",
    "--ignore-user-config",
    "--ignore-rules",
    "--strict-config",
    "--skip-git-repo-check",
    "--sandbox=read-only",
    "--json",
    "--color=never",
    "--web-search=disabled",
    "--no-subagents",
    "--no-read-memories",
    "--config=approval_policy=\"never\"",
    "--config=project_doc_max_bytes=0",
    "--config=skills.include_instructions=false",
    "--config=skills.bundled.enabled=false",
    "--config=analytics.enabled=false",
];
const OFF: &[&str] = &[
    "hooks",
    "plugins",
    "remote_plugin",
    "apps",
    "shell_tool",
    "unified_exec",
    "shell_snapshot",
    "multi_agent",
    "goals",
    "image_generation",
    "view_image",
    "browser_use",
    "browser_use_external",
    "browser_use_full_cdp_access",
    "computer_use",
    "in_app_browser",
    "tool_suggest",
    "skill_mcp_dependency_install",
    "code_mode_host",
    "sleep_tool",
    "workspace_dependencies",
    "auth_elicitation",
    "daemon_auto_start",
    "daemon_updates",
    "external_agent_memory_import",
    "statsig_gates",
];
/// Another way to pay or another server. The CLI never gets these, but who
/// sets one may expect it to be used, so a start refuses instead.
const OTHER_ROUTES: &[&str] = &[
    "CODEX_API_KEY",
    "CODEX_ACCESS_TOKEN",
    "OPENAI_API_KEY",
    "OPENAI_BASE_URL",
    "OPENAI_FEDERATION_RULE_ID",
    "OPENAI_IDENTITY_TOKEN_FILE",
    "OPENAI_WORKLOAD_IDENTITY_CONTEXT",
];

pub struct Codex {
    catalog: Arc<Catalog>,
    clock: Arc<dyn WallClock>,
    timeout: Duration,
    /// For a fake CLI, whose evidence can't be complete.
    fake: Option<Permission>,
    scheduled: bool,
    /// `JobPermission::of`, except for a fake CLI.
    job_permission: JobPermission,
}

impl Codex {
    pub fn new(catalog: Arc<Catalog>, clock: Arc<dyn WallClock>) -> Self {
        Self {
            catalog,
            clock,
            timeout: Duration::from_secs(30),
            fake: None,
            scheduled: false,
            job_permission: JobPermission::of(ProviderId::Codex),
        }
    }

    pub fn with_scheduled_starts(mut self) -> Self {
        self.scheduled = true;
        self
    }

    /// For tests with a fake CLI.
    pub fn with_permission(mut self, permission: Permission) -> Self {
        self.fake = Some(permission);
        self
    }

    /// The same for queued tasks, which need both.
    pub fn with_job_permission(mut self, permission: JobPermission) -> Self {
        self.job_permission = permission;
        self
    }

    /// Whether this version may start at all. The decision asks the same, but
    /// no caller can leave it out here.
    fn permission(&self) -> Permission {
        if self.scheduled {
            Permission::scheduled(ProviderId::Codex)
        } else {
            self.fake.unwrap_or(Permission::of(ProviderId::Codex))
        }
    }

    fn may_start(&self, version: Option<&str>) -> bool {
        if self.scheduled {
            return crate::scheduled_evidence(ProviderId::Codex, version)
                == StartEvidence::Scheduled;
        }
        let permission = self.permission();
        permission.allows(ProviderId::Codex)
            && crate::start::evidence(ProviderId::Codex, version, self.fake.is_some())
                == StartEvidence::Verified
    }

    /// Limit for one reading, retries included.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Read the CLI in use now, for the window.
    pub fn check(&self) -> Checked<AdapterError> {
        let answer = match self.catalog.executable(ProviderId::Codex) {
            Err(reason) => Answer::NoCli(reason),
            Ok(_) => match self.read(None) {
                Err(error) => Answer::Failed(error),
                Ok(read) => Answer::Read {
                    snapshot: read.snapshot.into(),
                    limits_problem: read.problem,
                },
            },
        };
        let version = self.catalog.known_version(ProviderId::Codex);
        let report = compatibility(ProviderId::Codex, version.as_deref());
        Checked {
            sign_in: report.inspect,
            limits: report.refresh,
            version,
            answer,
        }
    }

    fn read(&self, id: Option<InstallationId>) -> Outcome<Inspection> {
        let _running = self.catalog.enter().ok_or(AdapterError::Cancelled)?;
        let (executable, installation) = self.catalog.installation(ProviderId::Codex)?;
        if id.is_some_and(|id| id != installation.id) {
            return Err(AdapterError::IncompatibleCli);
        }
        let (account, limits) = self.ask(&executable)?;
        let limits = match limits {
            Some(Err(Fault::Ended(Ended::Cancelled))) => return Err(AdapterError::Cancelled),
            other => other.map(|limits| limits.map_err(AdapterError::from)),
        };
        let problem = limits.as_ref().and_then(|l| l.as_ref().err()).copied();
        let snapshot = snapshot(installation, account, limits, self.clock.now());
        Ok(Inspection { snapshot, problem })
    }

    fn ask(&self, executable: &Executable) -> Outcome<Answers> {
        let deadline = Instant::now() + self.timeout;
        let mut retries = RETRIES.iter();
        loop {
            let answers = Server::start(executable, deadline, &|| self.catalog.closing())
                .and_then(|mut server| server.answers());
            let fault = match &answers {
                Ok((_, Some(Err(fault)))) | Err(fault) => Some(*fault),
                Ok(_) => None,
            };
            let delay = fault.filter(Fault::passing).and_then(|_| retries.next());
            match delay {
                Some(delay) if Instant::now() + *delay < deadline => {
                    let until = Instant::now() + *delay;
                    while Instant::now() < until {
                        if self.catalog.closing() {
                            return Err(AdapterError::Cancelled);
                        }
                        sleep(Duration::from_millis(10));
                    }
                }
                _ => return Ok(answers?),
            }
        }
    }
}

impl Codex {
    /// One run of the CLI, for a start or for a queued task. None when it may
    /// have sent and did not end clearly. After a start it also reads the reset
    /// of the new period.
    fn once<T>(
        &self,
        operation: Operation,
        request: &Request<'_>,
        text: fn(&Output) -> Option<T>,
    ) -> Outcome<(Option<T>, Option<UtcInstant>)> {
        let permission = self.permission();
        // Before anything runs, also a check. `Tree::spawn` asks again.
        let job = operation == Operation::Job;
        if !permission.allows(ProviderId::Codex)
            || (job && !self.job_permission.allows(ProviderId::Codex))
        {
            return Err(AdapterError::Unsupported);
        }
        if OTHER_ROUTES.iter().any(|name| env::var_os(name).is_some()) {
            return Err(AdapterError::NotASubscription);
        }
        let _running = self.catalog.enter().ok_or(AdapterError::Cancelled)?;
        let cancelled = || self.catalog.closing() || (request.cancelled)();
        let (executable, installation) = self.catalog.installation(ProviderId::Codex)?;
        if request.installation != installation.id || !self.may_start(executable.version()) {
            return Err(AdapterError::IncompatibleCli);
        }
        let executable = executable
            .with_permission(permission)
            .with_job_permission(self.job_permission);
        let read = |route: bool| -> Outcome<Snapshot> {
            let deadline = Instant::now() + self.timeout;
            let mut server = Server::start(&executable, deadline, &cancelled)?;
            if route && !server.uses_subscription()? {
                return Err(AdapterError::NotASubscription);
            }
            let (account, limits) = server.answers()?;
            let limits = limits.transpose().map_err(AdapterError::from)?.map(Ok);
            let now = self.clock.now();
            Ok(snapshot(installation.clone(), account, limits, now))
        };
        let before = read(true)?;
        match before.auth {
            Field::Known(Auth::ChatGpt) => {}
            Field::Known(Auth::SignedOut) => return Err(AdapterError::ExpiredLogin),
            _ => return Err(AdapterError::NotASubscription),
        }
        if before.confirmed_pool(0) != Some(request.pool) {
            return Err(AdapterError::AccountChanged);
        }
        if before.billing != Field::Known(Billing::Subscription) {
            return Err(AdapterError::NotASubscription);
        }
        let mut args: Vec<OsString> = EXEC.iter().map(Into::into).collect();
        args.extend(OFF.iter().map(|name| format!("--disable={name}").into()));
        args.push("-".into());
        let clock = &*self.clock;
        let answer = send(
            &executable,
            operation,
            &args,
            request,
            clock,
            &cancelled,
            text,
        )?;
        let after = || began(&before, &read(false).ok()?);
        let reset = if job || answer.is_none() {
            None
        } else {
            after()
        };
        Ok((answer, reset))
    }
}

impl Adapter for Codex {
    fn capabilities(&self) -> Capabilities {
        let version = self.catalog.known_version(ProviderId::Codex);
        let report = compatibility(ProviderId::Codex, version.as_deref());
        Capabilities {
            discover: true,
            inspect: report.inspect.may_read(),
            refresh: report.refresh.may_read(),
            execute: self.may_start(version.as_deref()),
            // The local ID stays the same for the next account.
            link: false,
        }
    }

    /// The installation in use. The catalog lists the others.
    fn discover(&self) -> Outcome<Vec<Installation>> {
        let _running = self.catalog.enter().ok_or(AdapterError::Cancelled)?;
        Ok(vec![self.catalog.installation(ProviderId::Codex)?.1])
    }

    fn inspect(&self, installation: InstallationId) -> Outcome<Inspection> {
        self.read(Some(installation))
    }

    fn refresh(&self, installation: InstallationId, account: AccountRef) -> Outcome<Inspection> {
        let read = self.read(Some(installation))?;
        // Without limits the account may simply not be named.
        let unnamed = read.problem.is_some() && matches!(read.snapshot.account, Field::Missing(_));
        if read.snapshot.account != Field::Known(account) && !unnamed {
            return Err(AdapterError::AccountChanged);
        }
        Ok(read)
    }

    fn execute(&self, request: Request<'_>) -> Outcome<Receipt> {
        let read = |output: &Output| completed(output).then_some(());
        let (accepted, reset_at) = self.once(Operation::Start, &request, read)?;
        Ok(match receipt(accepted) {
            Receipt::Accepted { .. } => Receipt::Accepted { reset_at },
            other => other,
        })
    }

    fn run_job(&self, request: Request<'_>) -> Outcome<JobAnswer> {
        Ok(answer(self.once(Operation::Job, &request, text_of)?.0))
    }
}

/// Whether the CLI says that the model answered. Only the type of each event
/// is read. Codex explains a failure only in text for people and tries again
/// by itself, so no failure shows that OpenAI refused every request.
fn completed(output: &Output) -> bool {
    #[derive(serde::Deserialize)]
    struct Event {
        r#type: String,
    }
    let events: Result<Vec<Event>, _> = serde_json::Deserializer::from_slice(&output.stdout)
        .into_iter()
        .collect();
    let has = |events: &[Event], name| events.iter().any(|event| event.r#type == name);
    output.code == Some(0)
        && events.is_ok_and(|all| has(&all, "turn.completed") && !has(&all, "turn.failed"))
}

/// The answer to a queued task. A step that is not an answer, such as a command,
/// means that the CLI did more than it was asked to, so the end is not clear.
fn text_of(output: &Output) -> Option<String> {
    let events: Vec<Value> = serde_json::Deserializer::from_slice(&output.stdout)
        .into_iter()
        .collect::<Result<_, _>>()
        .ok()
        .filter(|_| completed(output))?;
    let mut text = vec![];
    for event in events {
        if event["item"].is_null() {
            continue;
        }
        match event["item"]["type"].as_str()? {
            "agent_message" if event["type"] == "item.completed" => {
                text.push(event["item"]["text"].as_str()?.to_owned());
            }
            "agent_message" | "reasoning" | "error" => {}
            _ => return None,
        }
    }
    Some(text.join("\n\n"))
}

/// The end of a five-hour period that did not run before and runs now. With a
/// future reset before, a period may have been running already.
fn began(before: &Snapshot, after: &Snapshot) -> Option<UtcInstant> {
    if before.confirmed_pool(0)? != after.confirmed_pool(0)? {
        return None;
    }
    let short = |snapshot: &Snapshot| {
        let Field::Known(pools) = &snapshot.pools else {
            return None;
        };
        let Field::Known(meters) = &pools.first()?.meters else {
            return None;
        };
        let main = |m: &&Meter| m.scope == Field::Known(Scope::Account);
        let short = |m: &&Meter| m.period == Field::Known(Period::Short);
        meters.iter().filter(main).find(short).cloned()
    };
    let now = |snapshot: &Snapshot| match snapshot.observed_at {
        Field::Known(now) => Some(now.value()),
        Field::Missing(_) => None,
    };
    let (old, new) = (short(before)?, short(after)?);
    match old.reset_at {
        Field::Known(reset) if reset.value() <= now(before)? => {}
        Field::Missing(Missing::NotReported) => {}
        _ => return None,
    }
    let (Field::Known(reset), Field::Known(length)) = (new.reset_at, new.duration_seconds) else {
        return None;
    };
    let left = (reset.value() - now(after)?).whole_seconds();
    (1..=i64::from(length.get()) + SKEW)
        .contains(&left)
        .then_some(reset)
}

/// The account, and its limits when it can have any.
type Answers = (Account, Option<Result<Limits, Fault>>);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    Ended(Ended),
    /// The code of an error response. Its text may hold account data.
    Refused(i64),
    /// Not the documented shape.
    Invalid,
    AccountChanged,
}

impl Fault {
    fn passing(&self) -> bool {
        matches!(
            self,
            Self::Ended(Ended::Unavailable | Ended::Malformed) | Self::Refused(OVERLOADED)
        )
    }
}

impl From<Fault> for AdapterError {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::Ended(ended) => unanswered(ended),
            Fault::Refused(OVERLOADED) => Self::Throttled { retry_after: None },
            Fault::AccountChanged => Self::AccountChanged,
            Fault::Invalid | Fault::Refused(NO_METHOD | BAD_PARAMS) => Self::IncompatibleCli,
            Fault::Refused(_) => Self::UnavailableField,
        }
    }
}

struct Server<'a> {
    session: Session,
    /// The answer to `initialize`.
    hello: Value,
    deadline: Instant,
    cancelled: &'a dyn Fn() -> bool,
    last_id: i64,
    account_changed: bool,
    limits_changed: bool,
}

impl<'a> Server<'a> {
    fn start(
        executable: &Executable,
        deadline: Instant,
        cancelled: &'a dyn Fn() -> bool,
    ) -> Result<Self, Fault> {
        let args = ["app-server".into()];
        let session = Session::start(executable, Operation::ReadAccount, &args, MAX_LINE)
            .ok_or(Fault::Ended(Ended::Unavailable))?;
        let mut server = Self {
            session,
            hello: Value::Null,
            deadline,
            cancelled,
            last_id: 0,
            account_changed: false,
            limits_changed: false,
        };
        let hello = json!({
            "clientInfo": {
                "name": "milkmysub",
                "title": "MilkMySub",
                "version": env!("CARGO_PKG_VERSION"),
            },
            // Without this a configured gateway may open a browser to sign in.
            "capabilities": { "explicitGatewayOauth": true },
        });
        server.hello = match server.request("initialize", hello) {
            Err(Fault::Refused(code)) if code != OVERLOADED => return Err(Fault::Invalid),
            answer => answer?,
        };
        server.send(json!({ "method": "initialized" }))?;
        Ok(server)
    }

    /// Whether `codex exec` would use the saved ChatGPT sign-in with OpenAI and
    /// add nothing to the message. Anything unknown or unexpected says no.
    fn uses_subscription(&mut self) -> Result<bool, Fault> {
        let read = self.request("config/read", json!({ "includeLayers": true }))?;
        let rules = self.request("configRequirements/read", Value::Null)?;
        let config = &read["config"];
        let unset = |key: &str, default: Option<&str>| match config.get(key) {
            Some(Value::Null) => true,
            Some(Value::String(value)) => Some(value.as_str()) == default,
            _ => false,
        };
        let own = unset("model_provider", Some("openai"))
            && unset("openai_base_url", None)
            && unset("chatgpt_base_url", Some("https://chatgpt.com/backend-api/"))
            && unset("profile", None)
            && unset("forced_login_method", None)
            // `exec` ignores this setting, so it could find another sign-in.
            && unset("cli_auth_credentials_store", Some("file"));
        // `exec` ignores the user's configuration, but not an administrator's.
        let layers = read["layers"].as_array().is_some_and(|layers| {
            layers
                .iter()
                .all(|layer| match layer["name"]["type"].as_str() {
                    Some("packagedDefaults") => true,
                    Some("user") => layer["name"]["profile"].is_null(),
                    Some(_) => layer["config"].as_object().is_some_and(Map::is_empty),
                    None => false,
                })
        });
        let managed = rules.get("requirements") != Some(&Value::Null);
        // The one instruction file that no option turns off.
        let home = self.hello["codexHome"].as_str().map(Path::new);
        let instructions = home.filter(|home| home.is_absolute()).is_none_or(|home| {
            ["AGENTS.md", "AGENTS.override.md"].iter().any(|name| {
                match fs::metadata(home.join(name)) {
                    Ok(file) => file.len() > 0,
                    Err(error) => error.kind() != io::ErrorKind::NotFound,
                }
            })
        });
        Ok(own && layers && !managed && !instructions)
    }

    fn answers(&mut self) -> Result<Answers, Fault> {
        for round in 1..=ROUNDS {
            self.account_changed = false;
            let mut account =
                account(&self.request("account/read", json!({"refreshToken": false}))?)
                    .ok_or(Fault::Invalid)?;
            if self.account_changed {
                continue;
            }
            if account.auth != Auth::ChatGpt {
                return Ok((account, None));
            }
            self.limits_changed = false;
            let mut limits = self.limits();
            if limits.is_ok() && self.limits_changed {
                // An update carries only some fields, so read them all again.
                limits = self.limits();
            }
            let other = limits.as_ref().is_ok_and(|limits| {
                let ids = limits.account_id.as_ref().zip(account.id.as_ref());
                ids.is_some_and(|(limits, account)| limits != account)
            });
            // An answer from before the change may belong to the old account.
            if self.account_changed || (other && round < ROUNDS) {
                continue;
            }
            if other {
                // Codex does not promise that both IDs are of one kind. When
                // they keep differing, neither one identifies the account.
                account.id = None;
                if let Ok(limits) = &mut limits {
                    limits.account_id = None;
                }
            }
            return Ok((account, Some(limits)));
        }
        Err(Fault::AccountChanged)
    }

    fn limits(&mut self) -> Result<Limits, Fault> {
        limits(&self.request("account/rateLimits/read", Value::Null)?).ok_or(Fault::Invalid)
    }

    fn send(&mut self, message: Value) -> Result<(), Fault> {
        let sent = self.session.send(message.to_string().as_bytes());
        sent.map_err(Fault::Ended)
    }

    /// Ask once and wait for the answer with the same ID.
    fn request(&mut self, method: &str, params: Value) -> Result<Value, Fault> {
        debug_assert!(METHODS.contains(&method));
        self.last_id += 1;
        let mut message = json!({ "id": self.last_id, "method": method });
        if !params.is_null() {
            message["params"] = params;
        }
        self.send(message)?;
        loop {
            let left = self.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Fault::Ended(Ended::TimedOut));
            }
            let line = self.session.receive(left, self.cancelled);
            let mut message: Map<String, Value> =
                serde_json::from_slice(&line.map_err(Fault::Ended)?).map_err(|_| Fault::Invalid)?;
            let id = message.remove("id");
            match (message.get("method").map(Value::as_str), id) {
                (Some(Some("account/updated")), None) => self.account_changed = true,
                (Some(Some("account/rateLimits/updated")), None) => self.limits_changed = true,
                (Some(_), None) => {}
                // The server asks for approvals, tokens or input. Give none.
                (Some(_), Some(id)) => {
                    let error = json!({ "code": NO_METHOD, "message": "not supported" });
                    self.send(json!({ "id": id, "error": error }))?;
                }
                (None, Some(id)) if id == self.last_id => {
                    if let Some(error) = message.get("error") {
                        let code = error["code"].as_i64().ok_or(Fault::Invalid)?;
                        return Err(Fault::Refused(code));
                    }
                    return message.remove("result").ok_or(Fault::Invalid);
                }
                (None, Some(_)) => {}
                (None, None) => return Err(Fault::Invalid),
            }
        }
    }
}

struct Account {
    auth: Auth,
    billing: Billing,
    plan: Option<String>,
    label: Option<String>,
    id: Option<String>,
    user: Option<String>,
}

/// None when the answer lacks what every version so far has sent.
fn account(answer: &Value) -> Option<Account> {
    answer["requiresOpenaiAuth"].as_bool()?;
    let account = &answer["account"];
    let (auth, billing) = match account {
        Value::Null => (Auth::SignedOut, Billing::Unknown),
        account => match account["type"].as_str()? {
            // The limits tell what pays.
            "chatgpt" => (Auth::ChatGpt, Billing::Unknown),
            "apiKey" => (Auth::ApiKey, Billing::Metered),
            "amazonBedrock" => (Auth::Bedrock, Billing::Metered),
            "gcp" => (Auth::Other, Billing::Metered),
            _ => (Auth::Other, Billing::Unknown),
        },
    };
    Some(Account {
        auth,
        billing,
        plan: text(&account["planType"]).filter(|plan| plan != "unknown"),
        label: text(&account["workspaceName"]).or_else(|| masked(&text(&account["email"])?)),
        id: text(&answer["workspaceRouting"]["chatgptAccountId"]),
        user: text(&answer["userId"]),
    })
}

struct Group {
    id: String,
    name: Option<String>,
    windows: Vec<(&'static str, Value)>,
}

struct Limits {
    account_id: Option<String>,
    billing: Billing,
    groups: Vec<Group>,
}

fn limits(answer: &Value) -> Option<Limits> {
    let single = answer["rateLimits"].as_object()?;
    let group = |id: String, limits: &Value| Group {
        id,
        name: text(&limits["limitName"]),
        windows: ["primary", "secondary"]
            .into_iter()
            .filter(|slot| !limits[slot].is_null())
            .map(|slot| (slot, limits[slot].clone()))
            .collect(),
    };
    let mut groups: Vec<Group> = match &answer["rateLimitsByLimitId"] {
        Value::Null => vec![],
        all => all
            .as_object()?
            .iter()
            .filter_map(|(id, limits)| Some(group(text(&json!(id))?, limits)))
            .collect(),
    };
    // `rateLimits` repeats one of the groups. Add it only if it is missing.
    let single_id = single.get("limitId").and_then(text);
    let repeated = match &single_id {
        Some(id) => groups.iter().any(|group| group.id == *id),
        None => !groups.is_empty(),
    };
    if !repeated {
        let id = single_id.unwrap_or_else(|| MAIN.into());
        groups.insert(0, group(id, &answer["rateLimits"]));
    }
    groups.sort_by_key(|group| group.id != MAIN);
    let credits = &answer["rateLimits"]["credits"];
    Some(Limits {
        account_id: text(&answer["accountId"]),
        billing: match (&credits["hasCredits"], &credits["unlimited"]) {
            (Value::Bool(false), Value::Bool(false)) => Billing::Subscription,
            (Value::Bool(_), Value::Bool(_)) => Billing::Mixed,
            _ => Billing::Unknown,
        },
        groups,
    })
}

fn snapshot(
    installation: Installation,
    account: Account,
    limits: Option<Result<Limits, AdapterError>>,
    now: UtcInstant,
) -> Snapshot {
    let reported = |text: Option<String>| match (text, account.auth) {
        (Some(text), _) => Field::Known(text),
        (None, Auth::SignedOut) => Field::Missing(Missing::SignedOut),
        (None, Auth::ChatGpt) => Field::Missing(Missing::NotReported),
        (None, _) => Field::Missing(Missing::NotApplicable),
    };
    let mut billing = account.billing;
    let mut named = account.id.clone();
    let mut identity = None;
    let pools = match limits {
        None if account.auth == Auth::SignedOut => Field::Missing(Missing::SignedOut),
        None => Field::Missing(Missing::NotApplicable),
        // The answer did not have the documented shape.
        Some(Err(AdapterError::IncompatibleCli)) => Field::Missing(Missing::Unsupported),
        Some(Err(_)) => Field::Missing(Missing::NotReported),
        Some(Ok(limits)) => {
            billing = limits.billing;
            named = limits.account_id.or(named);
            identity = named.as_deref().zip(account.user.as_deref());
            // Members of one workspace have separate allowances, so an
            // account ID alone does not identify a pool.
            let allowance = match identity {
                Some((id, user)) => local_id(&["allowance", id, user]),
                None => local_id(&["unresolved", &installation.id.0.to_string()]),
            };
            let version = match &installation.cli_version {
                Field::Known(version) => Some(version.as_str()),
                Field::Missing(_) => None,
            };
            let meters: Vec<Meter> = limits
                .groups
                .iter()
                .flat_map(|group| group.windows.iter().map(move |w| (group, w)))
                .map(|(group, (slot, window))| Meter {
                    id: MeterId(local_id(&[&allowance.to_string(), &group.id, slot])),
                    scope: Field::Known(if group.id == MAIN {
                        Scope::Account
                    } else {
                        Scope::ModelGroup(group.name.clone().unwrap_or(group.id.clone()))
                    }),
                    ..meter(window, now, |seconds| {
                        codex_rule(version, account.plan.as_deref(), &group.id, seconds)
                    })
                })
                .collect();
            Field::Known(vec![Pool {
                allowance: AllowanceId(allowance),
                identity: match identity {
                    Some(_) => Identity::Verified,
                    None => Identity::Unresolved,
                },
                meters: if meters.is_empty() {
                    Field::Missing(Missing::NotReported)
                } else {
                    Field::Known(meters)
                },
            }])
        }
    };
    if identity.is_none() {
        identity = named.as_deref().zip(account.user.as_deref());
    }
    Snapshot {
        version: Version::V1,
        installation,
        source: Field::Known(Source::AppServer),
        observed_at: Field::Known(now),
        account: match (identity, account.auth) {
            (Some((id, user)), Auth::ChatGpt) => Field::Known(AccountRef {
                billing_account: AccountId(local_id(&["account", id, user])),
                workspace: WorkspaceId(local_id(&["workspace", id])),
            }),
            (_, Auth::SignedOut) => Field::Missing(Missing::SignedOut),
            _ => Field::Missing(Missing::NotReported),
        },
        label: reported(account.label.clone()),
        plan: reported(account.plan.clone()),
        auth: Field::Known(account.auth),
        billing: Field::Known(billing),
        pools,
    }
}

/// Each value is checked alone, so one odd field does not hide the others.
fn meter(window: &Value, now: UtcInstant, rule: impl Fn(u32) -> Rule) -> Meter {
    let duration = checked(&window["windowDurationMins"], |minutes| {
        let seconds = u32::try_from(minutes.checked_mul(60)?).ok()?;
        NonZeroU32::new(seconds)
    });
    let seconds = match duration {
        Field::Known(seconds) => Some(seconds.get()),
        Field::Missing(_) => None,
    };
    let now_unix = now.value().unix_timestamp();
    let reset_at = checked(&window["resetsAt"], |unix| {
        // A reset beyond the period means another unit, such as milliseconds.
        let latest = now_unix + seconds.map_or(366 * DAY, i64::from) + DAY;
        (0..=latest).contains(&unix).then_some(())?;
        utc(OffsetDateTime::from_unix_timestamp(unix).ok()?)
    });
    let used = window["usedPercent"].as_i64();
    let used = used.and_then(|used| Percentage::try_from(used as f64).ok());
    Meter {
        id: MeterId(Uuid::nil()),
        source: Field::Known(Source::AppServer),
        observed_at: Field::Known(now),
        freshness: match used {
            Some(_) => Freshness::Fresh,
            None => Freshness::Unavailable(Missing::Unverified),
        },
        period: match seconds.map(i64::from) {
            None => Field::Missing(Missing::NotReported),
            Some(s) if s < DAY => Field::Known(Period::Short),
            Some(s) if s == 7 * DAY => Field::Known(Period::Weekly),
            Some(s) if (28 * DAY..=31 * DAY).contains(&s) => Field::Known(Period::Monthly),
            Some(_) => Field::Known(Period::Other),
        },
        scope: Field::Missing(Missing::NotReported),
        rule: Field::Known(seconds.map_or(Rule::Unknown, rule)),
        duration_seconds: duration,
        reset_at,
        reading: match used {
            Some(used) => Field::Known(Reading {
                usage: Usage::Percentage {
                    used,
                    native: Field::Missing(Missing::NotReported),
                },
                // Codex has no field that says whether a period is running.
                window: Window::Unknown,
            }),
            None => Field::Missing(Missing::Unverified),
        },
    }
}

fn checked<T>(value: &Value, read: impl Fn(i64) -> Option<T>) -> Field<T> {
    if value.is_null() {
        return Field::Missing(Missing::NotReported);
    }
    let known = value.as_i64().and_then(read);
    known.map_or(Field::Missing(Missing::Unverified), Field::Known)
}

pub(crate) fn masked(email: &str) -> Option<String> {
    let (name, domain) = email.rsplit_once('@')?;
    Some(format!("{}•••@{domain}", name.chars().next()?))
}

fn local_id(parts: &[&str]) -> Uuid {
    crate::values::local_id(ProviderId::Codex, parts)
}
