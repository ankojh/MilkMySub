//! `mms providers` and `mms use`: discover installed CLIs and choose which one to run.
use crate::{
    app::{self, App},
    format::{ALL_PROVIDERS, provider_name, unusable_text},
    output,
};
use mms_domain::ProviderId;
use mms_providers::{Found, InstallPage, Problem as CliProblem, Selected, Status, Unusable};
use mms_storage::Chosen;
use std::{
    env,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};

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
    let status = match found.status {
        Status::Ready => "ready".to_owned(),
        Status::NeedsConfirmation => "needs confirmation (outside known folders)".to_owned(),
        Status::Broken(CliProblem::NodeMissing) => {
            format!("needs Node.js ({})", InstallPage::Node.address())
        }
        Status::Broken(CliProblem::UnknownWrapper) => "broken (unrecognized wrapper)".to_owned(),
    };
    let _ = writeln!(out, "     Version: {version}, Status: {status}");
}

pub fn use_installation(app: &App, provider: ProviderId, path: PathBuf, yes: bool) -> i32 {
    let path = if path.is_absolute() {
        path
    } else {
        match env::current_dir() {
            Ok(dir) => dir.join(path),
            Err(_) => path,
        }
    };

    // Scan never executes any binary; locate only inspects the file.
    let found = find_in_list(&app.catalog.scan(provider), &path);
    let found = match found {
        Some(found) => found,
        None => {
            if let Err(reason) = app.catalog.locate(provider, &path) {
                output::write_stderr(&format!("{}\n", unusable_text(provider, reason)));
                return 1;
            }
            match find_in_list(&app.catalog.scan(provider), &path) {
                Some(found) => found,
                None => {
                    output::write_stderr(&format!(
                        "{}\n",
                        unusable_text(provider, Unusable::Missing)
                    ));
                    return 1;
                }
            }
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
            let notice = format!(
                "Resolved path: {}\nThis file is outside the folders MilkMySub knows. Only confirm it if you installed {} there.\n",
                found.resolved.display(),
                provider_name(provider),
            );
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

    let Selected { path, confirmed } = match app.catalog.select(provider, found.id) {
        Ok(selected) => selected,
        Err(reason) => {
            output::write_stderr(&format!("{}\n", unusable_text(provider, reason)));
            return 1;
        }
    };
    app.refresher.switch(provider, false);

    let to_string = |p: PathBuf| p.into_os_string().into_string();
    let (Ok(path_str), Ok(confirmed_str)) = (to_string(path), confirmed.map(to_string).transpose())
    else {
        output::write_stderr("Could not save choice: path is not valid UTF-8.\n");
        return 1;
    };
    let chosen = Chosen {
        path: path_str,
        confirmed: confirmed_str,
    };
    if let Err(reason) = app.try_store(|store| store.save_chosen(provider, &chosen)) {
        app::report_unavailable(reason);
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

fn find_in_list(found: &[Found], path: &Path) -> Option<Found> {
    if let Some(item) = found
        .iter()
        .find(|item| item.path == path || item.resolved == path)
    {
        return Some(item.clone());
    }
    let canonical = fs::canonicalize(path).ok()?;
    found
        .iter()
        .find(|item| fs::canonicalize(&item.resolved).ok().as_ref() == Some(&canonical))
        .cloned()
}
