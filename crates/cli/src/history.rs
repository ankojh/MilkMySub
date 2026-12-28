//! `mms history [keep DAYS | clear]`: view retention and clear saved readings without reading providers.
use crate::{
    app::{self, App},
    output,
};

use crate::retention::{CLEAR_WARNING, format_days, retention_delete_warning};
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
        let notice = format!("{}\n", retention_delete_warning(current, days));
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

    let notice = format!("{CLEAR_WARNING}\n");
    if output::print_stdout(&notice) != 0 {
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
