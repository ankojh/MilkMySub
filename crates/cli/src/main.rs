//! Headless command-line interface for MilkMySub (`mms`).
mod app;
mod output;
mod status;

use clap::{Parser, Subcommand, ValueEnum, error::ErrorKind};
use mms_domain::ProviderId;
use std::process::ExitCode;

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

fn main() -> ExitCode {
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
    };

    app.shut_down();
    if app.interrupted() {
        return ExitCode::from(130);
    }
    ExitCode::from(code as u8)
}
