//! Headless command-line interface for MilkMySub (`mms`).
mod app;
mod connect;
mod format;
mod output;
mod providers;
mod status;
mod status_line;

use clap::{Parser, Subcommand, ValueEnum, error::ErrorKind};
use mms_domain::ProviderId;
use std::{
    env,
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Parser)]
#[command(
    name = "mms",
    version,
    about = "Read AI subscription usage and reset times from the terminal"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show plan, usage and reset times of connected subscriptions
    Status {
        /// Show only this provider
        provider: Option<ProviderArg>,
        /// Print the serialized Subscriptions payload as JSON
        #[arg(long)]
        json: bool,
    },
    /// List providers, connection state and installed CLIs
    Providers {
        /// Print one JSON object per provider with its installations
        #[arg(long)]
        json: bool,
    },
    /// Check one or all providers and connect those that answer
    Connect {
        /// Check only this provider (omit to try all three)
        provider: Option<ProviderArg>,
    },
    /// Disconnect a provider without signing out its CLI or deleting history
    Disconnect {
        /// Provider to disconnect
        provider: ProviderArg,
    },
    /// Choose which CLI installation to use for a provider
    Use {
        /// Provider to configure
        provider: ProviderArg,
        /// Path to the CLI executable
        path: PathBuf,
        /// Confirm an installation outside the known install folders
        #[arg(long)]
        yes: bool,
    },
    /// Inspect, add or remove the Claude Code status line helper
    StatusLine {
        #[command(subcommand)]
        action: Option<StatusLineAction>,
        /// Apply the previewed settings change without prompting
        #[arg(long, global = true)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum StatusLineAction {
    /// Preview and add the status line helper to Claude Code settings
    Add,
    /// Preview and remove the status line helper from Claude Code settings
    Remove,
}

#[derive(Clone, Copy, ValueEnum)]
enum ProviderArg {
    Codex,
    Claude,
    #[value(name = "opencode")]
    OpenCode,
}

impl From<ProviderArg> for ProviderId {
    fn from(arg: ProviderArg) -> Self {
        match arg {
            ProviderArg::Codex => Self::Codex,
            ProviderArg::Claude => Self::ClaudeCode,
            ProviderArg::OpenCode => Self::OpenCode,
        }
    }
}

/// When copied under the helper's file name, `mms` acts as Claude Code's
/// status line helper and passes limits straight through without CLI parsing.
fn invoked_as_status_line_helper() -> bool {
    let matches = |path: &Path| {
        path.file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| stem.eq_ignore_ascii_case("milkmysub-status-line"))
    };
    env::args_os()
        .next()
        .map(PathBuf::from)
        .is_some_and(|path| matches(&path))
        || env::current_exe().is_ok_and(|path| matches(&path))
}

fn main() -> ExitCode {
    if invoked_as_status_line_helper() {
        mms_providers::pass_limits();
    }

    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => {
            let rendered = err.render().to_string();
            match err.kind() {
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => {
                    let _ = output::write_stdout(&rendered);
                    return ExitCode::SUCCESS;
                }
                _ => {
                    output::write_stderr(&rendered);
                    return ExitCode::from(err.exit_code() as u8);
                }
            }
        }
    };

    let app = match app::App::open() {
        Ok(app) => app,
        Err(reason) => {
            let (why, recovery) = app::unavailable_message(reason);
            output::write_stderr(&format!("{why} {recovery}\n"));
            return ExitCode::from(1);
        }
    };

    let code = match cli.command {
        Command::Status { provider, json } => status::run(&app, provider.map(Into::into), json),
        Command::Providers { json } => providers::list(&app, json),
        Command::Connect { provider } => connect::connect(&app, provider.map(Into::into)),
        Command::Disconnect { provider } => connect::disconnect(&app, provider.into()),
        Command::Use {
            provider,
            path,
            yes,
        } => providers::use_installation(&app, provider.into(), path, yes),
        Command::StatusLine { action, yes } => {
            let action = action.map(|a| match a {
                StatusLineAction::Add => status_line::Action::Add,
                StatusLineAction::Remove => status_line::Action::Remove,
            });
            status_line::run(&app, action, yes)
        }
    };

    app.shut_down();
    if app.interrupted() {
        return ExitCode::from(130);
    }
    ExitCode::from(code as u8)
}
