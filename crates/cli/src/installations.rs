//! Inspect first, then commit only the installation that was shown.
use crate::{
    app,
    format::{provider_name, unusable_text},
};
use mms_domain::ProviderId;
use mms_providers::{
    Catalog, Found, InstallPage, Problem as CliProblem, Selected, Status, Unusable,
};
use mms_refresh::{Ledger, Refresher};
use mms_storage::Chosen;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

pub fn installation_status_text(status: Status) -> String {
    match status {
        Status::Ready => "ready".to_owned(),
        Status::NeedsConfirmation => "needs confirmation (outside known folders)".to_owned(),
        Status::Broken(CliProblem::NodeMissing) => {
            format!("needs Node.js ({})", InstallPage::Node.address())
        }
        Status::Broken(CliProblem::UnknownWrapper) => "broken (unrecognized wrapper)".to_owned(),
    }
}

/// Inspects a user-provided path without ever executing it, returning its
/// [`Found`] entry so callers can confirm `Status::NeedsConfirmation` before
/// calling [`commit_installation`].
pub fn inspect_installation_path(
    catalog: &Catalog,
    provider: ProviderId,
    raw_path: &Path,
) -> Result<Found, Unusable> {
    let path = if raw_path.is_absolute() {
        raw_path.to_path_buf()
    } else {
        match env::current_dir() {
            Ok(dir) => dir.join(raw_path),
            Err(_) => raw_path.to_path_buf(),
        }
    };

    // Scan never executes any binary; locate only inspects the file.
    if let Some(found) = find_in_list(&catalog.scan(provider), &path) {
        return Ok(found);
    }
    catalog.locate(provider, &path)?;
    find_in_list(&catalog.scan(provider), &path).ok_or(Unusable::Missing)
}

/// Explanation shown before confirming a CLI outside the known install folders.
pub fn confirm_path_notice(provider: ProviderId, found: &Found) -> String {
    format!(
        "Resolved path: {}\nThis file is outside the folders MilkMySub knows. Only confirm it if you installed {} there.",
        found.resolved.display(),
        provider_name(provider),
    )
}

/// Commits an already-confirmed installation into the catalog and store and
/// clears the previous provider reading so the new CLI is read fresh.
pub fn commit_installation(
    catalog: &Catalog,
    refresher: &std::sync::Arc<Refresher>,
    ledger: &Ledger,
    provider: ProviderId,
    found: &Found,
) -> Result<Chosen, String> {
    if let Status::Broken(problem) = found.status {
        return Err(unusable_text(provider, Unusable::Broken(problem)).to_owned());
    }
    // A previously confirmed file may no longer be the selected one.
    if found.status == Status::Ready
        && catalog
            .scan(provider)
            .iter()
            .any(|current| current.id == found.id && current.status == Status::NeedsConfirmation)
    {
        return Err("This installation needs confirmation. Choose it again.".into());
    }
    let Selected { path, confirmed } = catalog
        .select(provider, found.id)
        .map_err(|reason| unusable_text(provider, reason).to_owned())?;
    refresher.switch(provider, false);

    let to_string = |p: PathBuf| p.into_os_string().into_string();
    let (Ok(path_str), Ok(confirmed_str)) = (to_string(path), confirmed.map(to_string).transpose())
    else {
        return Err("Could not save choice: path is not valid UTF-8.".to_owned());
    };
    let chosen = Chosen {
        path: path_str,
        confirmed: confirmed_str,
    };
    app::with_ledger(ledger, |store| store.save_chosen(provider, &chosen))
        .map_err(app::unavailable_text)?;
    Ok(chosen)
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
