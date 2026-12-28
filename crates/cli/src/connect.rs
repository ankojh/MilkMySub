//! `mms connect` and `mms disconnect`: check provider CLIs and save connection decisions.
use crate::{
    app::App,
    format::{
        ALL_PROVIDERS, adapter_error_text, auth_name, format_local_time, format_pools,
        login_command, provider_cli_name, provider_name, text_field, unusable_text,
    },
    output,
};
use mms_domain::{
    Auth, Field, ProviderId, Snapshot, UtcInstant,
    adapter::{AdapterError, Inspection, WallClock},
};
use mms_providers::{Answer, Checked, Evidence, InstallPage, Listed, NoLimits, Unusable};
use std::fmt::Write;

pub fn connect(app: &App, provider: Option<ProviderId>) -> i32 {
    let targets: &[ProviderId] = match &provider {
        Some(id) => std::slice::from_ref(id),
        None => &ALL_PROVIDERS,
    };
    let now = app.clock.now();
    let zone = iana_time_zone::get_timezone().ok();
    let mut out = String::new();
    let mut connected_count = 0usize;

    for (index, &id) in targets.iter().enumerate() {
        if app.interrupted() {
            return 130;
        }
        if index > 0 {
            out.push('\n');
        }
        let connected = match id {
            ProviderId::Codex => {
                let result = run_check(
                    app,
                    id,
                    || app.codex.check(),
                    |error: &AdapterError| Some(*error),
                );
                format_codex(&mut out, result, now, zone.as_deref())
            }
            ProviderId::ClaudeCode => {
                let result = run_check(app, id, || app.claude.check(), |_| None);
                format_claude(&mut out, result, now, zone.as_deref())
            }
            ProviderId::OpenCode => {
                let result = run_check(app, id, || app.open_code.check(), |_| None);
                format_opencode(&mut out, result, zone.as_deref())
            }
        };
        if connected {
            connected_count += 1;
        }
    }

    if connected_count > 0 {
        out.push('\n');
        out.push_str(output::DESKTOP_APP_NOTE);
    }

    if let Err(err) = output::write_stdout(&out) {
        output::write_stderr(&format!("Could not write output: {err}\n"));
        return 1;
    }

    if connected_count > 0 { 0 } else { 1 }
}

pub fn disconnect(app: &App, provider: ProviderId) -> i32 {
    if app
        .with_store(|store| store.save_connected(provider, false))
        .is_none()
    {
        output::write_stderr(&format!(
            "Could not save disconnect decision for {}.\n",
            provider_name(provider)
        ));
        return 1;
    }
    app.refresher.switch(provider, false);

    let name = provider_name(provider);
    let mut out = format!(
        "Disconnected {name}.\nThe {name} CLI stays signed in and saved history stays intact.\n"
    );
    if provider == ProviderId::ClaudeCode {
        out.push_str("If the Claude Code status line helper is installed, remove it separately with `mms status-line remove`.\n");
    }
    out.push_str(output::DESKTOP_APP_NOTE);
    if let Err(err) = output::write_stdout(&out) {
        output::write_stderr(&format!("Could not write output: {err}\n"));
        return 1;
    }
    0
}

/// Runs the adapter check through `Refresher::check` and persists `connected`
/// only after a result switches the source on, matching the desktop app.
fn run_check<P>(
    app: &App,
    provider: ProviderId,
    read: impl FnOnce() -> Checked<P>,
    problem: fn(&P) -> Option<AdapterError>,
) -> Result<(Checked<P>, bool), UtcInstant> {
    let checked = app.refresher.check(provider, || {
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
    })?;
    let connected = if app.refresher.is_on(provider) {
        if app
            .with_store(|store| store.save_connected(provider, true))
            .is_some()
        {
            true
        } else {
            output::write_stderr(&format!(
                "Could not save connection for {}.\n",
                provider_name(provider)
            ));
            false
        }
    } else {
        false
    };
    Ok((checked, connected))
}

fn write_header<P>(out: &mut String, provider: ProviderId, checked: &Checked<P>) {
    let name = provider_name(provider);
    match &checked.version {
        Some(version) => {
            let _ = writeln!(out, "{name} ({version})");
        }
        None => {
            let _ = writeln!(out, "{name}");
        }
    }
    if !matches!(checked.answer, Answer::NoCli(_)) && checked.sign_in.evidence == Evidence::Untested
    {
        let _ = writeln!(out, "  Note: {}", checked.sign_in.reason);
    }
}

fn write_paused(out: &mut String, provider: ProviderId, again_at: UtcInstant, zone: Option<&str>) {
    let _ = writeln!(out, "{}", provider_name(provider));
    let _ = writeln!(
        out,
        "  Not connected: {} asked for a pause. Try again after {}.",
        provider_name(provider),
        format_local_time(again_at, zone)
    );
}

fn write_no_cli(out: &mut String, provider: ProviderId, reason: Unusable) {
    let _ = writeln!(out, "  Not connected: {}", unusable_text(provider, reason));
    let cli = provider_cli_name(provider);
    let step = match reason {
        Unusable::Missing => format!(
            "Install {} from {}, then run `mms connect {cli}`.",
            provider_name(provider),
            InstallPage::from(provider).address()
        ),
        Unusable::Broken(mms_providers::Problem::NodeMissing) => format!(
            "Install Node.js from {}, then run `mms connect {cli}`.",
            InstallPage::Node.address()
        ),
        Unusable::Broken(mms_providers::Problem::UnknownWrapper) => format!(
            "Reinstall {} from {}, then run `mms connect {cli}`.",
            provider_name(provider),
            InstallPage::from(provider).address()
        ),
        Unusable::ChoiceMissing | Unusable::NeedsConfirmation | Unusable::UnsafeLocation => {
            format!("Run `mms providers` and choose a CLI with `mms use {cli} <path>`.")
        }
    };
    let _ = writeln!(out, "  Next step: {step}");
}

fn write_failed(out: &mut String, provider: ProviderId, error: AdapterError, instead: &str) {
    let _ = writeln!(out, "  Not connected: {}", adapter_error_text(error));
    let step = if error == AdapterError::ExpiredLogin {
        format!(
            "Run `{}`, then run `mms connect {}` again.",
            login_command(provider),
            provider_cli_name(provider)
        )
    } else {
        instead.to_owned()
    };
    let _ = writeln!(out, "  Next step: {step}");
}

fn write_sign_in_and_plan(out: &mut String, snapshot: &Snapshot, show_account: bool) {
    if let Field::Known(auth) = snapshot.auth {
        let _ = writeln!(out, "  Sign-in: {}", auth_name(auth));
    }
    if show_account {
        let _ = writeln!(out, "  Account: {}", text_field(&snapshot.label));
    }
    let _ = writeln!(out, "  Plan: {}", text_field(&snapshot.plan));
}

fn format_codex(
    out: &mut String,
    result: Result<(Checked<AdapterError>, bool), UtcInstant>,
    now: UtcInstant,
    zone: Option<&str>,
) -> bool {
    let Ok((checked, connected)) = result else {
        let Err(again_at) = result else {
            unreachable!()
        };
        write_paused(out, ProviderId::Codex, again_at, zone);
        return false;
    };
    write_header(out, ProviderId::Codex, &checked);
    match &checked.answer {
        Answer::NoCli(reason) => write_no_cli(out, ProviderId::Codex, *reason),
        Answer::Failed(error) => {
            write_failed(out, ProviderId::Codex, *error, checked.sign_in.instead)
        }
        Answer::Read {
            snapshot,
            limits_problem,
        } => match snapshot.auth {
            Field::Known(Auth::SignedOut) => {
                let _ = writeln!(out, "  Sign-in: {}", auth_name(Auth::SignedOut));
                let _ = writeln!(
                    out,
                    "  Next step: Run `codex login`, then run `mms connect codex` again."
                );
            }
            Field::Known(Auth::ChatGpt) => {
                write_sign_in_and_plan(out, snapshot, true);
                format_pools(out, &snapshot.pools, now, zone);
                if let Some(err) = limits_problem {
                    let _ = writeln!(out, "  Limits problem: {}", adapter_error_text(*err));
                    let _ = writeln!(out, "  Next step: {}", checked.limits.instead);
                }
            }
            Field::Known(Auth::ApiKey) => {
                let _ = writeln!(out, "  Sign-in: {}", auth_name(Auth::ApiKey));
                let _ = writeln!(
                    out,
                    "  Note: Codex uses an API key, so there are no subscription limits."
                );
            }
            _ => {
                let auth = match snapshot.auth {
                    Field::Known(auth) => auth_name(auth),
                    Field::Missing(_) => "Unknown",
                };
                let _ = writeln!(out, "  Sign-in: {auth}");
                let _ = writeln!(
                    out,
                    "  Note: Codex does not use a ChatGPT subscription, so there are no subscription limits."
                );
            }
        },
    }
    connected
}

fn format_claude(
    out: &mut String,
    result: Result<(Checked<NoLimits>, bool), UtcInstant>,
    now: UtcInstant,
    zone: Option<&str>,
) -> bool {
    let Ok((checked, connected)) = result else {
        let Err(again_at) = result else {
            unreachable!()
        };
        write_paused(out, ProviderId::ClaudeCode, again_at, zone);
        return false;
    };
    write_header(out, ProviderId::ClaudeCode, &checked);
    match &checked.answer {
        Answer::NoCli(reason) => write_no_cli(out, ProviderId::ClaudeCode, *reason),
        Answer::Failed(error) => {
            write_failed(out, ProviderId::ClaudeCode, *error, checked.sign_in.instead)
        }
        Answer::Read {
            snapshot,
            limits_problem,
        } => match snapshot.auth {
            Field::Known(Auth::SignedOut) => {
                let _ = writeln!(out, "  Sign-in: {}", auth_name(Auth::SignedOut));
                let _ = writeln!(
                    out,
                    "  Next step: Run `claude auth login`, then run `mms connect claude` again."
                );
            }
            Field::Known(Auth::Subscription) => {
                write_sign_in_and_plan(out, snapshot, false);
                if let Some(reason) = limits_problem {
                    write_claude_no_limits(out, *reason);
                } else {
                    format_pools(out, &snapshot.pools, now, zone);
                }
            }
            Field::Known(Auth::ApiKey) => {
                let _ = writeln!(out, "  Sign-in: {}", auth_name(Auth::ApiKey));
                let _ = writeln!(
                    out,
                    "  Note: Claude Code uses an API key, so there are no subscription limits."
                );
            }
            _ => {
                let auth = match snapshot.auth {
                    Field::Known(auth) => auth_name(auth),
                    Field::Missing(_) => "Unknown",
                };
                let _ = writeln!(out, "  Sign-in: {auth}");
                let _ = writeln!(
                    out,
                    "  Note: Claude Code does not use a Claude subscription sign-in, so there are no subscription limits."
                );
            }
        },
    }
    connected
}

fn write_claude_no_limits(out: &mut String, reason: NoLimits) {
    match reason {
        NoLimits::NotSetUp => {
            let _ = writeln!(
                out,
                "  Limits: Claude Code passes limits only to a status line, which is not set up."
            );
            let _ = writeln!(
                out,
                "  Next step: Run `mms status-line add` to set up the helper, or open Settings > Usage in Claude."
            );
        }
        NoLimits::Waiting => {
            let _ = writeln!(
                out,
                "  Limits: No limits yet. Start a new Claude Code session; limits arrive with its first answer."
            );
        }
        NoLimits::SignInChanged => {
            let _ = writeln!(
                out,
                "  Limits: Sign-in changed, so earlier limits were deleted. Start a new Claude Code session to collect new limits."
            );
        }
        NoLimits::SignInUnclear => {
            let _ = writeln!(
                out,
                "  Limits: Claude Code did not report when this sign-in expires, so limits cannot be tied to this sign-in."
            );
            let _ = writeln!(
                out,
                "  Next step: Update Claude Code, run `claude auth login`, then run `mms connect claude` again."
            );
        }
        NoLimits::StorageFailed => {
            let _ = writeln!(
                out,
                "  Limits: MilkMySub could not write to its data folder to store limits."
            );
        }
    }
}

fn format_opencode(
    out: &mut String,
    result: Result<(Checked<Listed>, bool), UtcInstant>,
    zone: Option<&str>,
) -> bool {
    let Ok((checked, connected)) = result else {
        let Err(again_at) = result else {
            unreachable!()
        };
        write_paused(out, ProviderId::OpenCode, again_at, zone);
        return false;
    };
    write_header(out, ProviderId::OpenCode, &checked);
    match &checked.answer {
        Answer::NoCli(reason) => write_no_cli(out, ProviderId::OpenCode, *reason),
        Answer::Failed(error) => {
            write_failed(out, ProviderId::OpenCode, *error, checked.sign_in.instead)
        }
        Answer::Read { limits_problem, .. } => match limits_problem {
            Some(listed) => {
                let mut names: Vec<&str> = Vec::new();
                if listed.go {
                    names.push("OpenCode Go");
                }
                if listed.zen {
                    names.push("OpenCode Zen");
                }
                names.extend(listed.others.iter().map(String::as_str));
                let _ = writeln!(out, "  Providers set up: {}", names.join(", "));
                if listed.go {
                    let _ = writeln!(out, "  Limits: Not available from the OpenCode CLI.");
                    let _ = writeln!(out, "  Next step: {}", checked.limits.instead);
                } else {
                    let _ = writeln!(
                        out,
                        "  Note: OpenCode Go is not set up here, so there are no Go limits to show."
                    );
                }
            }
            None => {
                let _ = writeln!(out, "  Status: no providers set up");
                let _ = writeln!(
                    out,
                    "  Next step: Run `opencode auth login`, then run `mms connect opencode` again."
                );
            }
        },
    }
    connected
}
