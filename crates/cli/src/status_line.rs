//! `mms status-line [add|remove] [--yes]`: inspect and manage the Claude Code status line helper.
use crate::{
    app::App,
    output::{self, Confirm},
};
use mms_providers::{Change, Installed, Manual, Refused, Setup};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Add,
    Remove,
}

pub fn run(app: &App, action: Option<Action>, yes: bool) -> i32 {
    let line = app.claude.status_line();
    let setup = line.look();
    let other_runs = setup.installed == Installed::Elsewhere && line.runs();

    match action {
        None => show(&setup, other_runs),
        Some(Action::Add) => add(line, &setup, other_runs, yes),
        Some(Action::Remove) => remove(line, &setup, yes),
    }
}

fn show(setup: &Setup, other_runs: bool) -> i32 {
    let mut out = String::new();
    let _ = writeln!(out, "Settings file: {}", setup.file);
    let status = match setup.installed {
        Installed::Yes => "installed",
        Installed::Elsewhere if other_runs => {
            "installed (another MilkMySub helper is already set up for this data folder)"
        }
        Installed::Elsewhere => "installed elsewhere (another copy or moved binary)",
        Installed::ByHand => "installed by hand (MilkMySub does not edit this command)",
        Installed::No => "not installed",
    };
    let _ = writeln!(out, "Status: {status}");
    format_command(&mut out, "Current command", setup.current.as_deref());

    if let Some(problem) = setup.problem {
        let _ = writeln!(out, "Problem: {}", manual_text(problem));
        if let Some(cmd) = &setup.with_helper
            && !matches!(problem, Manual::HelperMissing | Manual::Disabled)
        {
            format_command(&mut out, "Command for manual setup", Some(cmd));
        }
    } else if setup.installed == Installed::No && setup.can_add {
        let _ = writeln!(
            out,
            "Next step: Run `mms status-line add` to preview and install the helper."
        );
    } else if setup.installed == Installed::Elsewhere && !other_runs && setup.can_add {
        let _ = writeln!(
            out,
            "Next step: Run `mms status-line add` to update to this binary, or `mms status-line remove` to remove it."
        );
    }

    if let Err(err) = output::write_stdout(&out) {
        output::write_stderr(&format!("Could not write output: {err}\n"));
        return 1;
    }
    0
}

fn add(line: &mms_providers::StatusLine, setup: &Setup, other_runs: bool, yes: bool) -> i32 {
    if setup.installed == Installed::Yes {
        let _ = output::write_stdout(&format!(
            "Claude Code status line helper is already set up in {}. Nothing changed.\n",
            setup.file
        ));
        return 0;
    }
    if other_runs {
        let _ = output::write_stdout(
            "A MilkMySub status line helper (such as the desktop app's) already runs and writes to this data folder. Nothing changed.\n",
        );
        return 0;
    }
    if setup.installed == Installed::ByHand {
        let _ = output::write_stdout(&format!(
            "MilkMySub's status line helper is already set up by hand in {}. Nothing changed.\n",
            setup.file
        ));
        return 0;
    }
    if !setup.can_add {
        let mut err = String::new();
        match setup.problem {
            Some(problem) => {
                let _ = writeln!(err, "{}", manual_text(problem));
                if let Some(cmd) = &setup.with_helper
                    && !matches!(problem, Manual::HelperMissing | Manual::Disabled)
                {
                    format_command(&mut err, "Command for manual setup", Some(cmd));
                }
            }
            None => {
                let _ = writeln!(err, "Cannot add the Claude Code status line helper.");
            }
        }
        output::write_stderr(&err);
        return 1;
    }

    let mut preview = String::new();
    let _ = writeln!(preview, "File: {}", setup.file);
    format_command(&mut preview, "Current command", setup.current.as_deref());
    format_command(&mut preview, "After change", setup.with_helper.as_deref());
    let _ = writeln!(
        preview,
        "The helper saves only the two rate-limit percentages, their reset times and observation times on this computer."
    );
    if let Err(err) = output::write_stdout(&preview) {
        output::write_stderr(&format!("Could not write output: {err}\n"));
        return 1;
    }

    match output::confirm("Apply this change?", yes) {
        Confirm::Yes => {}
        Confirm::NoTerminal => {
            output::write_stderr(
                "Refused: confirmation required to edit Claude Code settings. Re-run in a terminal or pass --yes.\n",
            );
            return 1;
        }
        Confirm::No => {
            let _ = output::write_stdout("Cancelled. Nothing was changed.\n");
            return 1;
        }
    }

    match line.change(Change::Add, setup.shown) {
        Ok(_) => {
            let _ = output::write_stdout(&format!(
                "Claude Code status line helper installed in {}.\nStart a new Claude Code session to collect limits.\n",
                setup.file
            ));
            0
        }
        Err(refused) => {
            output::write_stderr(&format!("{}\n", refused_text(refused)));
            1
        }
    }
}

fn remove(line: &mms_providers::StatusLine, setup: &Setup, yes: bool) -> i32 {
    if setup.installed == Installed::No {
        let _ = output::write_stdout(
            "Claude Code status line helper is not installed. Nothing changed.\n",
        );
        return 0;
    }
    if setup.installed == Installed::ByHand {
        output::write_stderr(&format!(
            "MilkMySub's status line helper was added by hand in {}. Remove `milkmysub-status-line` from that file yourself.\n",
            setup.file
        ));
        return 1;
    }
    if !setup.can_remove {
        let mut err = String::new();
        if let Some(problem) = setup.problem {
            let _ = writeln!(err, "{}", manual_text(problem));
        } else {
            let _ = writeln!(err, "Cannot remove the Claude Code status line helper.");
        }
        match &setup.without_helper {
            Some(cmd) => format_command(&mut err, "Command after manual removal", Some(cmd)),
            None => {
                let _ = writeln!(err, "Remove `statusLine` from {} yourself.", setup.file);
            }
        }
        output::write_stderr(&err);
        return 1;
    }

    let mut preview = String::new();
    let _ = writeln!(preview, "File: {}", setup.file);
    format_command(&mut preview, "Current command", setup.current.as_deref());
    format_command(
        &mut preview,
        "After change",
        setup.without_helper.as_deref(),
    );
    let _ = writeln!(
        preview,
        "Saved Claude Code limit samples will also be deleted."
    );
    if let Err(err) = output::write_stdout(&preview) {
        output::write_stderr(&format!("Could not write output: {err}\n"));
        return 1;
    }

    match output::confirm("Apply this change?", yes) {
        Confirm::Yes => {}
        Confirm::NoTerminal => {
            output::write_stderr(
                "Refused: confirmation required to edit Claude Code settings. Re-run in a terminal or pass --yes.\n",
            );
            return 1;
        }
        Confirm::No => {
            let _ = output::write_stdout("Cancelled. Nothing was changed.\n");
            return 1;
        }
    }

    match line.change(Change::Remove, setup.shown) {
        Ok(_) => {
            let _ = output::write_stdout(&format!(
                "Claude Code status line helper removed from {}.\n",
                setup.file
            ));
            0
        }
        Err(refused) => {
            output::write_stderr(&format!("{}\n", refused_text(refused)));
            1
        }
    }
}

fn format_command(out: &mut String, label: &str, command: Option<&str>) {
    match command {
        None => {
            let _ = writeln!(out, "{label}: none");
        }
        Some(cmd) if !cmd.contains('\n') => {
            let _ = writeln!(out, "{label}: {cmd}");
        }
        Some(cmd) => {
            let _ = writeln!(out, "{label}:");
            for line in cmd.lines() {
                let _ = writeln!(out, "  {line}");
            }
        }
    }
}

fn manual_text(problem: Manual) -> &'static str {
    match problem {
        Manual::Managed => {
            "An administrator manages Claude Code's status line or hooks on this computer, so MilkMySub doesn't change it."
        }
        Manual::Disabled => {
            "`disableAllHooks` in Claude Code's settings also turns off the status line. Remove it there first, then try again."
        }
        Manual::HelperMissing => {
            "MilkMySub couldn't locate its own executable to install the status line helper."
        }
        Manual::Linked => {
            "Claude Code's settings file is a symlink, so another tool may own it. Make the change there yourself."
        }
        Manual::ReadOnly => "Claude Code's settings file is read-only. Make the change yourself.",
        Manual::Unreadable => {
            "MilkMySub can't read Claude Code's settings file, so it doesn't change it. Check the file for errors, or make the change yourself."
        }
        Manual::NotACommand => {
            "Your status line isn't a command, so MilkMySub doesn't replace it. You can replace it yourself."
        }
        Manual::WindowsShell => {
            "On Windows, Claude Code runs the status line in Git Bash or PowerShell, and this command isn't the same in both. Make the change yourself."
        }
    }
}

fn refused_text(refused: Refused) -> &'static str {
    match refused {
        Refused::Outdated => {
            "Claude Code's settings changed after the preview, so nothing was written. Run the command again to see the new preview."
        }
        Refused::NotPossible => {
            "This change is no longer possible, so nothing was written. Run `mms status-line` to check the current state."
        }
        Refused::Failed => {
            "The settings file or helper couldn't be written. Check permissions and free space, then try again."
        }
    }
}
