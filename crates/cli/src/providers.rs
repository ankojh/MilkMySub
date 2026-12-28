//! `mms providers` and `mms use`: discover installed CLIs and choose which one to run.
use crate::{
    app::{self, App},
    format::{ALL_PROVIDERS, provider_name, unusable_text},
    installations::{
        commit_installation, confirm_path_notice, inspect_installation_path,
        installation_status_text,
    },
    output,
};
use mms_domain::ProviderId;
use mms_providers::{Found, InstallPage, Status, Unusable};
use std::{fmt::Write, path::PathBuf};

pub fn list(app: &App, json: bool) -> i32 {
    let setup = match app.try_setup() {
        Ok(setup) => setup,
        Err(reason) => {
            app::report_unavailable(reason);
            return 1;
        }
    };
    let mut entries = Vec::with_capacity(ALL_PROVIDERS.len());
    for provider in ALL_PROVIDERS {
        if app.interrupted() {
            return 130;
        }
        let connected = setup
            .connections
            .iter()
            .any(|decided| decided.provider == provider && decided.connected == Some(true));
        let installations = app.catalog.discover(provider, &|| app.interrupted());
        entries.push((provider, connected, installations));
    }

    if json {
        let payload: Vec<_> = entries
            .into_iter()
            .map(|(provider, connected, installations)| {
                serde_json::json!({
                    "provider": provider,
                    "connected": connected,
                    "installations": installations,
                })
            })
            .collect();
        return output::print_json(&payload, "providers");
    }

    let mut out = String::new();
    for (index, (provider, connected, installations)) in entries.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let state = if *connected {
            "connected"
        } else {
            "not connected"
        };
        let _ = writeln!(out, "{} ({state})", provider_name(*provider));
        if installations.is_empty() {
            let _ = writeln!(
                out,
                "  No CLI found. Install: {}",
                InstallPage::from(*provider).address()
            );
            continue;
        }
        for (idx, found) in installations.iter().enumerate() {
            format_installation(&mut out, idx + 1, found);
        }
    }
    output::print_stdout(&out)
}

fn format_installation(out: &mut String, number: usize, found: &Found) {
    let active = if found.in_use { " [in use]" } else { "" };
    let _ = writeln!(out, "  {number}. {}{active}", found.path.display());
    if found.resolved != found.path {
        let _ = writeln!(out, "     Resolved: {}", found.resolved.display());
    }
    let version = found.version.as_deref().unwrap_or("unknown");
    let status = installation_status_text(found.status);
    let _ = writeln!(out, "     Version: {version}, Status: {status}");
}

pub fn use_installation(app: &App, provider: ProviderId, path: PathBuf, yes: bool) -> i32 {
    let found = match inspect_installation_path(&app.catalog, provider, &path) {
        Ok(found) => found,
        Err(reason) => {
            output::write_stderr(&format!("{}\n", unusable_text(provider, reason)));
            return 1;
        }
    };

    match found.status {
        Status::Broken(problem) => {
            output::write_stderr(&format!(
                "{}\n",
                unusable_text(provider, Unusable::Broken(problem))
            ));
            return 1;
        }
        Status::NeedsConfirmation => {
            let notice = format!("{}\n", confirm_path_notice(provider, &found));
            if output::print_stdout(&notice) != 0 {
                return 1;
            }
            let refusal = format!(
                "Refused: {} is outside the known install folders. Re-run in a terminal to confirm or pass --yes.",
                found.resolved.display()
            );
            if let Err(code) = output::require_confirm("Use this file?", &refusal, yes) {
                return code;
            }
        }
        Status::Ready => {}
    }

    if let Err(err) =
        commit_installation(&app.catalog, &app.refresher, &app.ledger, provider, &found)
    {
        output::write_stderr(&format!("{err}\n"));
        return 1;
    }

    let mut out = format!(
        "{} will use {}.\n",
        provider_name(provider),
        found.resolved.display()
    );
    if found.path != found.resolved {
        let _ = writeln!(out, "Path: {}", found.path.display());
    }
    out.push_str(output::DESKTOP_APP_NOTE);
    output::print_stdout(&out)
}
