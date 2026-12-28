//! `mms history [keep DAYS | clear]`: view retention and clear saved readings without reading providers.
use crate::{
    app::{self, App},
    output,
};

pub fn show(app: &App) -> i32 {
    let prefs = match app.try_store(|store| store.preferences()) {
        Ok(prefs) => prefs,
        Err(reason) => {
            app::report_unavailable(reason);
            return 1;
        }
    };
    let line = if prefs.retention_days == 0 {
        "History is not kept (0 days; new usage readings are not recorded).\n".to_owned()
    } else {
        format!(
            "Keeping usage readings for {}.\n",
            format_days(prefs.retention_days)
        )
    };
    output::print_stdout(&line)
}

pub fn keep(app: &App, days: u16, yes: bool) -> i32 {
    let current = match app.try_store(|store| store.preferences()) {
        Ok(prefs) => prefs.retention_days,
        Err(reason) => {
            app::report_unavailable(reason);
            return 1;
        }
    };

    if days < current {
        let notice = if days == 0 {
            format!(
                "Changing history retention from {} to 0 days will delete saved usage readings and blocked-start reasons at once, and stop recording new ones.\n",
                format_days(current)
            )
        } else {
            format!(
                "Changing history retention from {} to {} will delete usage readings and blocked-start reasons older than {} at once.\n",
                format_days(current),
                format_days(days),
                format_days(days)
            )
        };
        if output::print_stdout(&notice) != 0 {
            return 1;
        }
        if let Err(code) = output::require_confirm(
            "Continue?",
            "Refused: shortening history retention deletes older readings at once. Re-run in a terminal or pass --yes.",
            yes,
        ) {
            return code;
        }
    }

    if !app.schedules.keep_for(days) {
        match app.try_store(|store| store.preferences().map(|_| ())) {
            Err(reason) => app::report_unavailable(reason),
            Ok(()) => output::write_stderr(
                "Could not save history retention. Check free disk space and permissions, then try again.\n",
            ),
        }
        return 1;
    }

    let text = if days == 0 && current > 0 {
        "History retention set to 0 days. Saved readings were deleted and new readings will not be recorded.\n"
            .to_owned()
    } else if days == 0 {
        "History retention set to 0 days. New readings will not be recorded.\n".to_owned()
    } else if days < current {
        format!(
            "History retention set to {}. Older readings were deleted.\n",
            format_days(days)
        )
    } else {
        format!("History retention set to {}.\n", format_days(days))
    };
    output::print_stdout(&text)
}

pub fn clear(app: &App, yes: bool) -> i32 {
    if let Err(reason) = app.try_store(|store| store.preferences()) {
        app::report_unavailable(reason);
        return 1;
    }

    let notice = "This deletes all saved usage readings and reasons for blocked starts. This can't be undone.\n\
What stays: your schedules, settings, CLI sign-ins, recorded requests under Activity, claimed reminders, and queued tasks with their data and results.\n";
    if output::print_stdout(notice) != 0 {
        return 1;
    }
    if let Err(code) = output::require_confirm(
        "Clear history for all providers?",
        "Refused: confirmation required to clear history. Re-run in a terminal or pass --yes.",
        yes,
    ) {
        return code;
    }

    if !app.schedules.clear() {
        match app.try_store(|store| store.preferences().map(|_| ())) {
            Err(reason) => app::report_unavailable(reason),
            Ok(()) => output::write_stderr(
                "Could not clear history. Check free disk space and permissions, then try again.\n",
            ),
        }
        return 1;
    }

    output::print_stdout("History cleared.\n")
}

fn format_days(days: u16) -> String {
    if days == 1 {
        "1 day".to_owned()
    } else {
        format!("{days} days")
    }
}
