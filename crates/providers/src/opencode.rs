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
    process::{Call, Operation, run},
    values::{local_id, plain},
};
use mms_domain::{
    AccountRef, AllowanceId, Auth, Billing, Field, Freshness, Installation, InstallationId, Meter,
    MeterId, Missing, Percentage, Period, ProviderId, Reading, Rule, Scope, Snapshot, Source,
    Usage, UtcInstant, Version, Window,
    adapter::{
        Adapter, AdapterError, Capabilities, Inspection, Outcome, Receipt, Request, WallClock,
    },
};
use serde::Serialize;
use serde_json::Value;
use std::{num::NonZeroU32, sync::Arc, time::Duration};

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

pub struct OpenCode {
    catalog: Arc<Catalog>,
    clock: Arc<dyn WallClock>,
}

impl OpenCode {
    pub fn new(catalog: Arc<Catalog>, clock: Arc<dyn WallClock>) -> Self {
        Self { catalog, clock }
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
        let call = Call {
            operation: Operation::ReadAccount,
            args: &["auth".into(), "list".into()],
            input: b"",
            timeout: Duration::from_secs(10),
            max_output: 256 * 1024,
        };
        let (result, _) = run(&executable, &call, &|| self.catalog.closing());
        let output = result.map_err(|error| unanswered(error.outcome))?;
        let listed = Some(output)
            .filter(|output| output.code == Some(0))
            .and_then(|output| listed(std::str::from_utf8(&output.stdout).ok()?))
            .ok_or(AdapterError::IncompatibleCli)?;
        Ok((snapshot(installation, &listed, self.clock.now()), listed))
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

    fn execute(&self, _: Request<'_>) -> Outcome<Receipt> {
        Err(AdapterError::Unsupported)
    }
}

/// Reads the styled list. Each block ends with a count, which has to match,
/// so a changed layout is an unknown answer and not a shorter list. The key's
/// location or kind has to follow the name in another style. It is left out,
/// and without that style nobody can tell where the name ends.
fn listed(output: &str) -> Option<Listed> {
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
                parts.next()?;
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
