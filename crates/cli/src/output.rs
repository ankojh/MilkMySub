//! Pipe-safe writing to stdout/stderr and terminal confirmation prompts.
use serde::Serialize;
use std::io::{self, IsTerminal, Write};

/// Printed after changing connections or CLI selections, since an open desktop
/// app keeps its own in-memory connection list until restart.
pub const DESKTOP_APP_NOTE: &str =
    "Note: If the MilkMySub desktop app is open, restart it to pick up this change.\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Confirm {
    Yes,
    No,
    NoTerminal,
}

// Keep machine output intact in pipes and escape sequences out of terminals.
fn write_text(mut stream: impl Write + IsTerminal, text: &str) -> io::Result<()> {
    if stream.is_terminal() {
        for line in text.split_inclusive('\n') {
            stream.write_all(crate::live::sanitize(line.trim_end_matches('\n')).as_bytes())?;
            if line.ends_with('\n') {
                stream.write_all(b"\n")?;
            }
        }
    } else {
        stream.write_all(text.as_bytes())?;
    }
    stream.flush()
}

/// Writes to stdout without panicking when the reader closes the pipe.
fn write_stdout(text: &str) -> io::Result<()> {
    match write_text(io::stdout().lock(), text) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(err) => Err(err),
    }
}

/// Writes to stdout and reports any write failure to stderr, returning an exit code.
pub fn print_stdout(text: &str) -> i32 {
    match write_stdout(text) {
        Ok(()) => 0,
        Err(err) => {
            write_stderr(&format!("Could not write output: {err}\n"));
            1
        }
    }
}

/// Serializes `value` as pretty JSON and writes it to stdout, reporting errors to stderr.
pub fn print_json<T: Serialize>(value: &T, what: &str) -> i32 {
    let mut text = match serde_json::to_string_pretty(value) {
        Ok(text) => text,
        Err(err) => {
            write_stderr(&format!("Could not serialize {what}: {err}\n"));
            return 1;
        }
    };
    text.push('\n');
    print_stdout(&text)
}

/// Writes an error message to stderr, ignoring a closed pipe.
pub fn write_stderr(text: &str) {
    let _ = write_text(io::stderr().lock(), text);
}

/// Confirms an action unless `yes` is set. Refuses without a terminal and
/// reports cancellation or refusal, returning `Err(1)` when not confirmed.
pub fn require_confirm(prompt: &str, refusal: &str, yes: bool) -> Result<(), i32> {
    match confirm(prompt, yes) {
        Confirm::Yes => Ok(()),
        Confirm::NoTerminal => {
            write_stderr(&format!("{refusal}\n"));
            Err(1)
        }
        Confirm::No => {
            let _ = print_stdout("Cancelled. Nothing was changed.\n");
            Err(1)
        }
    }
}

/// Confirms an action when `yes` is not set. Refuses when stdin is not a terminal.
fn confirm(prompt: &str, yes: bool) -> Confirm {
    if yes {
        return Confirm::Yes;
    }
    if !io::stdin().is_terminal() {
        return Confirm::NoTerminal;
    }
    if write_stdout(&format!("{prompt} [y/N] ")).is_err() {
        return Confirm::No;
    }
    let mut answer = String::new();
    if io::stdin().read_line(&mut answer).is_err() {
        return Confirm::No;
    }
    match answer.trim().to_ascii_lowercase().as_str() {
        "y" | "yes" => Confirm::Yes,
        _ => Confirm::No,
    }
}
