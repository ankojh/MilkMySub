//! Provider checks shared by setup and the command line.
use crate::format::{
    adapter_error_text, auth_name, format_local_time, login_command, provider_name, unusable_text,
};
use mms_domain::{
    Auth, Field, ProviderId, Snapshot, UtcInstant,
    adapter::{AdapterError, Inspection},
};
use mms_providers::{
    Answer, Checked, Claude, Codex, InstallPage, Listed, NoLimits, OpenCode, Unusable,
};
use mms_refresh::{Ledger, Refresher};
use mms_storage::Unavailable;

pub fn save_connection(
    ledger: &Ledger,
    provider: ProviderId,
    connected: bool,
) -> Result<(), Unavailable> {
    crate::app::with_ledger(ledger, |store| store.save_connected(provider, connected))
}

/// Raw check answer returned by running a provider adapter through `Refresher::check`.
pub enum ProviderCheck {
    Codex(Checked<AdapterError>),
    Claude(Checked<NoLimits>),
    OpenCode(Checked<Listed>),
    Paused(UtcInstant),
}

/// Concise summary of a provider check for interactive UI surfaces.
#[derive(Clone, Debug)]
pub struct CheckSummary {
    pub version: Option<String>,
    pub headline: String,
    pub next_step: Option<String>,
}

/// Runs the adapter check through `Refresher::check` without persisting the
/// connection decision yet, so callers can serialize store updates.
pub fn check_provider_raw(
    codex: &Codex,
    claude: &Claude,
    open_code: &OpenCode,
    refresher: &Refresher,
    provider: ProviderId,
) -> ProviderCheck {
    match provider {
        ProviderId::Codex => {
            match run_check_raw(refresher, provider, || codex.check(), |error| Some(*error)) {
                Ok(checked) => ProviderCheck::Codex(checked),
                Err(again) => ProviderCheck::Paused(again),
            }
        }
        ProviderId::ClaudeCode => match run_check_raw(
            refresher,
            provider,
            || claude.check(),
            |reason| match reason {
                NoLimits::Unavailable => Some(AdapterError::UnavailableField),
                _ => None,
            },
        ) {
            Ok(checked) => ProviderCheck::Claude(checked),
            Err(again) => ProviderCheck::Paused(again),
        },
        ProviderId::OpenCode => {
            match run_check_raw(refresher, provider, || open_code.check(), |_| None) {
                Ok(checked) => ProviderCheck::OpenCode(checked),
                Err(again) => ProviderCheck::Paused(again),
            }
        }
    }
}

fn run_check_raw<P>(
    refresher: &Refresher,
    provider: ProviderId,
    read: impl FnOnce() -> Checked<P>,
    problem: fn(&P) -> Option<AdapterError>,
) -> Result<Checked<P>, UtcInstant> {
    refresher.check(provider, || {
        let checked = read();
        let reading = match &checked.answer {
            Answer::NoCli(_) => Err(AdapterError::IncompatibleCli),
            Answer::Failed(error) => Err(*error),
            Answer::Read {
                snapshot,
                limits_problem,
            } => Ok(Inspection {
                snapshot: (**snapshot).clone(),
                problem: limits_problem.as_ref().and_then(problem),
            }),
        };
        (checked, reading)
    })
}

/// Summarizes a [`ProviderCheck`] into short status and next-step lines for the live UI.
pub fn summarize_check(
    provider: ProviderId,
    check: &ProviderCheck,
    zone: Option<&str>,
) -> CheckSummary {
    let name = provider_name(provider);
    match check {
        ProviderCheck::Paused(again_at) => CheckSummary {
            version: None,
            headline: format!(
                "{name} asked for a pause. Try again after {}.",
                format_local_time(*again_at, zone)
            ),
            next_step: None,
        },
        ProviderCheck::Codex(checked) => match &checked.answer {
            Answer::NoCli(reason) => no_cli_summary(provider, *reason, checked.version.clone()),
            Answer::Failed(err) => failed_summary(
                provider,
                *err,
                checked.sign_in.instead,
                checked.version.clone(),
            ),
            Answer::Read {
                snapshot,
                limits_problem,
            } => match snapshot.auth {
                Field::Known(Auth::SignedOut) => CheckSummary {
                    version: checked.version.clone(),
                    headline: "Signed out.".to_owned(),
                    next_step: Some(format!(
                        "Run `{}`, then press c to check again.",
                        login_command(provider)
                    )),
                },
                Field::Known(Auth::ChatGpt) => {
                    let next_step = limits_problem.map(|err| {
                        format!(
                            "Limits: {} {}",
                            adapter_error_text(err),
                            checked.limits.instead
                        )
                    });
                    CheckSummary {
                        version: checked.version.clone(),
                        headline: connected_headline(snapshot),
                        next_step,
                    }
                }
                Field::Known(Auth::ApiKey) => CheckSummary {
                    version: checked.version.clone(),
                    headline: "Signed in with an API key (no subscription limits).".to_owned(),
                    next_step: None,
                },
                _ => CheckSummary {
                    version: checked.version.clone(),
                    headline: "Not using a ChatGPT subscription (no subscription limits)."
                        .to_owned(),
                    next_step: None,
                },
            },
        },
        ProviderCheck::Claude(checked) => match &checked.answer {
            Answer::NoCli(reason) => no_cli_summary(provider, *reason, checked.version.clone()),
            Answer::Failed(err) => failed_summary(
                provider,
                *err,
                checked.sign_in.instead,
                checked.version.clone(),
            ),
            Answer::Read {
                snapshot,
                limits_problem,
            } => match snapshot.auth {
                Field::Known(Auth::SignedOut) => CheckSummary {
                    version: checked.version.clone(),
                    headline: "Signed out.".to_owned(),
                    next_step: Some(format!(
                        "Run `{}`, then press c to check again.",
                        login_command(provider)
                    )),
                },
                Field::Known(Auth::Subscription) => CheckSummary {
                    version: checked.version.clone(),
                    headline: connected_headline(snapshot),
                    next_step: limits_problem.map(claude_no_limits_short),
                },
                Field::Known(Auth::ApiKey) => CheckSummary {
                    version: checked.version.clone(),
                    headline: "Signed in with an API key (no subscription limits).".to_owned(),
                    next_step: None,
                },
                _ => CheckSummary {
                    version: checked.version.clone(),
                    headline: "Not using a Claude subscription (no subscription limits)."
                        .to_owned(),
                    next_step: None,
                },
            },
        },
        ProviderCheck::OpenCode(checked) => match &checked.answer {
            Answer::NoCli(reason) => no_cli_summary(provider, *reason, checked.version.clone()),
            Answer::Failed(err) => failed_summary(
                provider,
                *err,
                checked.sign_in.instead,
                checked.version.clone(),
            ),
            Answer::Read { limits_problem, .. } => match limits_problem {
                Some(listed) => {
                    let next_step = if listed.go {
                        Some(format!(
                            "Limits not available from CLI. {}",
                            checked.limits.instead
                        ))
                    } else {
                        Some(
                            "OpenCode Go is not set up here, so there are no Go limits.".to_owned(),
                        )
                    };
                    CheckSummary {
                        version: checked.version.clone(),
                        headline: format!("Providers set up: {}", listed_names(listed)),
                        next_step,
                    }
                }
                None => CheckSummary {
                    version: checked.version.clone(),
                    headline: "No providers set up.".to_owned(),
                    next_step: Some(format!(
                        "Run `{}`, then press c to check again.",
                        login_command(provider)
                    )),
                },
            },
        },
    }
}

fn connected_headline(snapshot: &Snapshot) -> String {
    let mut parts = Vec::new();
    if let Field::Known(auth) = snapshot.auth {
        parts.push(auth_name(auth));
    }
    if let Field::Known(plan) = &snapshot.plan
        && !plan.is_empty()
    {
        parts.push(plan.as_str());
    }
    if let Field::Known(label) = &snapshot.label
        && !label.is_empty()
    {
        parts.push(label.as_str());
    }
    if parts.is_empty() {
        "Signed in.".to_owned()
    } else {
        parts.join(", ")
    }
}

fn no_cli_summary(provider: ProviderId, reason: Unusable, version: Option<String>) -> CheckSummary {
    let step = match reason {
        Unusable::Missing => format!(
            "Install from {} or press u to choose.",
            InstallPage::from(provider).address()
        ),
        Unusable::Broken(mms_providers::Problem::NodeMissing) => format!(
            "Install Node.js from {}, then press c to check again.",
            InstallPage::Node.address()
        ),
        Unusable::Broken(mms_providers::Problem::UnknownWrapper) => format!(
            "Reinstall {} from {}, or press u to choose another installation.",
            provider_name(provider),
            InstallPage::from(provider).address()
        ),
        Unusable::ChoiceMissing | Unusable::NeedsConfirmation | Unusable::UnsafeLocation => {
            "Press u to choose or confirm a CLI installation.".to_owned()
        }
    };
    CheckSummary {
        version,
        headline: unusable_text(provider, reason).to_owned(),
        next_step: Some(step),
    }
}

fn failed_summary(
    provider: ProviderId,
    error: AdapterError,
    instead: &str,
    version: Option<String>,
) -> CheckSummary {
    let step = if error == AdapterError::ExpiredLogin {
        format!(
            "Run `{}`, then press c to check again.",
            login_command(provider)
        )
    } else {
        instead.to_owned()
    };
    CheckSummary {
        version,
        headline: adapter_error_text(error).to_owned(),
        next_step: Some(step),
    }
}

fn claude_no_limits_short(reason: NoLimits) -> String {
    match reason {
        NoLimits::OlderCli => {
            "Claude Code 2.1.358 or later is required to read limits. Update Claude Code."
                .to_owned()
        }
        NoLimits::Unavailable => {
            "Claude Code did not report usage limits. Try again or check Settings > Usage."
                .to_owned()
        }
        NoLimits::Waiting => {
            "No limits yet. Start a new Claude Code session; limits arrive with its first answer."
                .to_owned()
        }
        NoLimits::SignInChanged => {
            "Sign-in changed; start a new Claude Code session to collect new limits.".to_owned()
        }
        NoLimits::SignInUnclear => {
            "Sign-in expiry not reported. Update Claude Code and run `claude auth login`."
                .to_owned()
        }
        NoLimits::StorageFailed => {
            "MilkMySub could not write to its data folder to store limits.".to_owned()
        }
    }
}

pub fn listed_names(listed: &Listed) -> String {
    let mut names: Vec<&str> = Vec::new();
    if listed.go {
        names.push("OpenCode Go");
    }
    if listed.zen {
        names.push("OpenCode Zen");
    }
    names.extend(listed.others.iter().map(String::as_str));
    names.join(", ")
}
