//! `mms report [--output FILE] [--force]`: print or save diagnostics without personal data.
use crate::{
    app::{self, App},
    output,
};
use mms_dispatch::Access;
use mms_storage::Filter;
use std::{
    fs::OpenOptions,
    io::{self, Write},
    path::Path,
};

pub fn run(app: &App, output_path: Option<&Path>, force: bool) -> i32 {
    if let Err(reason) = app.try_resume(None) {
        app::report_unavailable(reason);
        return 1;
    }
    if app.interrupted() {
        return 130;
    }
    // `Schedules::report` turns an unreadable store into inline text, so verify readability first.
    if let Err(reason) = app.try_store(|store| {
        store.preferences()?;
        store.activity(&Filter::default(), 1)?;
        Ok(())
    }) {
        app::report_unavailable(reason);
        return 1;
    }

    let text = app.schedules.report(Access::Unknown);
    let Some(path) = output_path else {
        return output::print_stdout(&text);
    };

    if let Err(err) = write_report(path, &text, force) {
        if err.kind() == io::ErrorKind::AlreadyExists {
            output::write_stderr(&format!(
                "{} already exists. Pass --force to overwrite it.\n",
                path.display()
            ));
        } else {
            output::write_stderr(&format!("Could not write {}: {err}\n", path.display()));
        }
        return 1;
    }

    output::print_stdout(&format!(
        "Saved diagnostics report to {}.\n",
        path.display()
    ))
}

/// Writes `text` to `path`, refusing to overwrite an existing file unless
/// `force` is `true`.
pub fn write_report(path: &Path, text: &str, force: bool) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true);
    if force {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }
    let mut file = options.open(path)?;
    file.write_all(text.as_bytes())?;
    file.flush()
}
