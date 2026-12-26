//! Reads the Codex account and its limits through `codex app-server`.
//!
//! Each reading starts its own server, so it uses the current sign-in and
//! leaves nothing running. Only [`METHODS`] are ever requested.
use crate::{
    catalog::{Catalog, Unusable},
    clock::utc,
    compatibility::{Support, codex_rule, compatibility},
    launch::Executable,
    process::{Operation, Outcome as Ended, Session},
};
use mms_domain::{
    AccountId, AccountRef, AllowanceId, Auth, Billing, Field, Freshness, Identity, Installation,
    InstallationId, Meter, MeterId, Missing, Percentage, Period, Pool, ProviderId, Reading, Rule,
    Scope, Snapshot, Source, Usage, UtcInstant, Version, Window, WorkspaceId,
    adapter::{Adapter, AdapterError, Capabilities, Outcome, Receipt, Request, WallClock},
};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::{
    num::NonZeroU32,
    sync::Arc,
    thread::sleep,
    time::{Duration, Instant},
};
use time::OffsetDateTime;
use uuid::Uuid;

/// None of these starts a thread, a turn or a login.
const METHODS: [&str; 3] = ["initialize", "account/read", "account/rateLimits/read"];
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

/// What the window shows for Codex.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Checked {
    pub version: Option<String>,
    /// What this version is known to report, and what to do without it.
    pub sign_in: Support,
    pub limits: Support,
    pub answer: Answer,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// There is no CLI that may run.
    NoCli(Unusable),
    Failed(AdapterError),
    Read {
        snapshot: Box<Snapshot>,
        /// Why a signed-in account came without its limits.
        limits_problem: Option<AdapterError>,
    },
}

pub struct Codex {
    catalog: Arc<Catalog>,
    clock: Arc<dyn WallClock>,
    timeout: Duration,
}

impl Codex {
    pub fn new(catalog: Arc<Catalog>, clock: Arc<dyn WallClock>) -> Self {
        Self {
            catalog,
            clock,
            timeout: Duration::from_secs(30),
        }
    }

    /// Limit for one reading, retries included.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Read the CLI in use now, for the window.
    pub fn check(&self) -> Checked {
        let answer = match self.catalog.executable(ProviderId::Codex) {
            Err(reason) => Answer::NoCli(reason),
            Ok(_) => match self.read(None) {
                Err(error) => Answer::Failed(error),
                Ok((snapshot, limits_problem)) => Answer::Read {
                    snapshot: snapshot.into(),
                    limits_problem,
                },
            },
        };
        let version = self.version();
        let report = compatibility(ProviderId::Codex, version.as_deref());
        Checked {
            sign_in: report.inspect,
            limits: report.refresh,
            version,
            answer,
        }
    }

    /// Known once the CLI has run.
    fn version(&self) -> Option<String> {
        let executable = self.catalog.executable(ProviderId::Codex).ok()?;
        executable.version().map(Into::into)
    }

    fn installed(&self) -> Outcome<(Executable, Installation)> {
        let mut executable = self
            .catalog
            .executable(ProviderId::Codex)
            .map_err(|_| AdapterError::IncompatibleCli)?;
        // Without a version the reading goes on, as for any untested one.
        let _ = self
            .catalog
            .version(&mut executable, &|| self.catalog.closing());
        let path = executable.resolved().to_string_lossy();
        let installation = Installation {
            id: InstallationId(local_id(&["installation", &path])),
            provider: ProviderId::Codex,
            cli_version: match executable.version() {
                Some(version) => Field::Known(version.into()),
                None => Field::Missing(Missing::NotReported),
            },
        };
        Ok((executable, installation))
    }

    /// The error says why a signed-in account came without its limits.
    fn read(&self, id: Option<InstallationId>) -> Outcome<(Snapshot, Option<AdapterError>)> {
        let _running = self.catalog.enter().ok_or(AdapterError::Cancelled)?;
        let (executable, installation) = self.installed()?;
        if id.is_some_and(|id| id != installation.id) {
            return Err(AdapterError::IncompatibleCli);
        }
        let (account, limits) = self.ask(&executable)?;
        let limits = match limits {
            Some(Err(Fault::Ended(Ended::Cancelled))) => return Err(AdapterError::Cancelled),
            other => other.map(|limits| limits.map_err(AdapterError::from)),
        };
        let failed = limits.as_ref().and_then(|l| l.as_ref().err()).copied();
        let snapshot = snapshot(installation, account, limits, self.clock.now());
        Ok((snapshot, failed))
    }

    fn ask(&self, executable: &Executable) -> Outcome<Answers> {
        let deadline = Instant::now() + self.timeout;
        let mut retries = RETRIES.iter();
        loop {
            let answers = self.connect(executable, deadline);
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

    fn connect(&self, executable: &Executable, deadline: Instant) -> Result<Answers, Fault> {
        let closing = || self.catalog.closing();
        let mut server = Server::start(executable, deadline, &closing)?;
        for round in 1..=ROUNDS {
            server.account_changed = false;
            let mut account =
                account(&server.request("account/read", json!({"refreshToken": false}))?)
                    .ok_or(Fault::Invalid)?;
            if server.account_changed {
                continue;
            }
            if account.auth != Auth::ChatGpt {
                return Ok((account, None));
            }
            server.limits_changed = false;
            let mut limits = server.limits();
            if limits.is_ok() && server.limits_changed {
                // An update carries only some fields, so read them all again.
                limits = server.limits();
            }
            let other = limits.as_ref().is_ok_and(|limits| {
                let ids = limits.account_id.as_ref().zip(account.id.as_ref());
                ids.is_some_and(|(limits, account)| limits != account)
            });
            // An answer from before the change may belong to the old account.
            if server.account_changed || (other && round < ROUNDS) {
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
}

impl Adapter for Codex {
    fn capabilities(&self) -> Capabilities {
        let report = compatibility(ProviderId::Codex, self.version().as_deref());
        Capabilities {
            discover: true,
            inspect: report.inspect.may_read(),
            refresh: report.refresh.may_read(),
            execute: false,
        }
    }

    /// The installation in use. The catalog lists the others.
    fn discover(&self) -> Outcome<Vec<Installation>> {
        let _running = self.catalog.enter().ok_or(AdapterError::Cancelled)?;
        Ok(vec![self.installed()?.1])
    }

    fn inspect(&self, installation: InstallationId) -> Outcome<Snapshot> {
        Ok(self.read(Some(installation))?.0)
    }

    fn refresh(&self, installation: InstallationId, account: AccountRef) -> Outcome<Snapshot> {
        let (snapshot, failed) = self.read(Some(installation))?;
        if snapshot.account != Field::Known(account) {
            // Without limits the account may simply not be named.
            let signed_in = snapshot.auth == Field::Known(Auth::ChatGpt);
            let unnamed = signed_in && matches!(snapshot.account, Field::Missing(_));
            return Err(failed
                .filter(|_| unnamed)
                .unwrap_or(AdapterError::AccountChanged));
        }
        failed.map_or(Ok(snapshot), Err)
    }

    fn execute(&self, _: Request<'_>) -> Outcome<Receipt> {
        Err(AdapterError::Unsupported)
    }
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
            Fault::Ended(Ended::TimedOut) => Self::Timeout,
            Fault::Ended(Ended::Cancelled) => Self::Cancelled,
            Fault::Refused(OVERLOADED) => Self::Throttled { retry_after: None },
            Fault::AccountChanged => Self::AccountChanged,
            Fault::Ended(_) | Fault::Invalid | Fault::Refused(NO_METHOD | BAD_PARAMS) => {
                Self::IncompatibleCli
            }
            Fault::Refused(_) => Self::UnavailableField,
        }
    }
}

struct Server<'a> {
    session: Session,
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
        match server.request("initialize", hello) {
            Err(Fault::Refused(code)) if code != OVERLOADED => return Err(Fault::Invalid),
            answer => answer?,
        };
        server.send(json!({ "method": "initialized" }))?;
        Ok(server)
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

/// Short printable text, or nothing.
fn text(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    let plain = !text.is_empty() && text.len() <= 200 && !text.chars().any(char::is_control);
    plain.then(|| text.to_owned())
}

fn masked(email: &str) -> Option<String> {
    let (name, domain) = email.rsplit_once('@')?;
    Some(format!("{}•••@{domain}", name.chars().next()?))
}

/// The same input always gives the same ID, so nothing needs to be saved to
/// recognize an account again, and provider identifiers never leave here.
fn local_id(parts: &[&str]) -> Uuid {
    const SPACE: Uuid = Uuid::from_u128(0x5d0c_1f7e_93b4_4a52_8f6e_2b7a_c41d_9e30);
    let mut name = "codex".to_owned();
    for part in parts {
        name.push('\0');
        name.push_str(part);
    }
    Uuid::new_v5(&SPACE, name.as_bytes())
}
