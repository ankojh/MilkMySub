//! Headless command-line interface for MilkMySub (`mms`).
mod activity;
mod app;
mod connect;
mod format;
mod history;
mod output;
mod providers;
mod report;
mod schedule;
mod schedule_format;
mod status;
mod status_line;
mod suggest;

use clap::{Parser, Subcommand, ValueEnum, error::ErrorKind};
use mms_domain::ProviderId;
use mms_storage::{Filter, Outcome};
use std::{
    env,
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Parser)]
#[command(
    name = "mms",
    version,
    about = "Read AI subscription limits, plan schedules and inspect activity from the terminal"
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
    /// Show, preview or edit work schedules
    Schedule {
        #[command(subcommand)]
        action: Option<ScheduleAction>,
        /// Include the saved message text when showing schedules
        #[arg(long)]
        message: bool,
        /// Print the serialized View payload as JSON
        #[arg(long)]
        json: bool,
    },
    /// Pause scheduling across all subscriptions
    Pause,
    /// Resume scheduling (automatic sending remains unavailable)
    Resume,
    /// Suggest another subscription when a limit is used up
    Suggest {
        /// Print the serialized Suggestions payload as JSON
        #[arg(long)]
        json: bool,
    },
    /// Show recorded requests and blocked starts without reading providers
    Activity {
        /// Show only this provider
        #[arg(long)]
        provider: Option<ProviderArg>,
        /// Show only this outcome
        #[arg(long)]
        outcome: Option<OutcomeArg>,
        /// Show entries from this workday onward (YYYY-MM-DD)
        #[arg(long, value_name = "YYYY-MM-DD")]
        from: Option<String>,
        /// Show entries up to this workday (YYYY-MM-DD)
        #[arg(long, value_name = "YYYY-MM-DD")]
        until: Option<String>,
        /// Maximum number of entries to show
        #[arg(long, default_value_t = 20, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Print the serialized Rows payload as JSON
        #[arg(long)]
        json: bool,
    },
    /// Show or manage saved usage history without reading providers
    History {
        #[command(subcommand)]
        action: Option<HistoryAction>,
    },
    /// Print or save a diagnostics report without personal data
    Report {
        /// Save the report to this file instead of printing it
        #[arg(long, value_name = "FILE")]
        output: Option<PathBuf>,
        /// Overwrite the output file if it already exists
        #[arg(long, requires = "output")]
        force: bool,
    },
}

#[derive(Subcommand)]
enum StatusLineAction {
    /// Preview and add the status line helper to Claude Code settings
    Add,
    /// Preview and remove the status line helper from Claude Code settings
    Remove,
}

#[derive(Subcommand)]
enum ScheduleAction {
    /// Show saved schedules, pause state and unplanned subscriptions
    Show {
        /// Include the saved message text
        #[arg(long)]
        message: bool,
        /// Print the serialized View payload as JSON
        #[arg(long)]
        json: bool,
    },
    /// Create or edit a subscription's schedule
    Set {
        /// Provider of the subscription to edit
        subscription: ProviderArg,
        /// Start of the allowance ID when a provider has more than one subscription
        #[arg(long, value_name = "ID-START")]
        allowance: Option<String>,
        #[command(flatten)]
        edit: Box<schedule::EditArgs>,
    },
    /// Preview what a schedule edit would do without saving
    Preview {
        /// Provider of the subscription to preview
        subscription: ProviderArg,
        /// Start of the allowance ID when a provider has more than one subscription
        #[arg(long, value_name = "ID-START")]
        allowance: Option<String>,
        #[command(flatten)]
        edit: Box<schedule::EditArgs>,
        /// Compare with local usage history
        #[arg(long)]
        learn: bool,
        /// Print the serialized Preview payload as JSON
        #[arg(long)]
        json: bool,
    },
    /// Skip the next planned request for a subscription
    Skip {
        /// Provider of the subscription
        subscription: ProviderArg,
        /// Start of the allowance ID when a provider has more than one subscription
        #[arg(long, value_name = "ID-START")]
        allowance: Option<String>,
    },
    /// Undo a skipped request for a subscription
    Unskip {
        /// Provider of the subscription
        subscription: ProviderArg,
        /// Start of the allowance ID when a provider has more than one subscription
        #[arg(long, value_name = "ID-START")]
        allowance: Option<String>,
    },
    /// Switch automatic sending off for a subscription or all schedules
    Off {
        /// Provider of the subscription to switch off
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        subscription: Option<ProviderArg>,
        /// Start of the allowance ID when a provider has more than one subscription
        #[arg(long, value_name = "ID-START", conflicts_with = "all")]
        allowance: Option<String>,
        /// Switch off all schedules
        #[arg(long)]
        all: bool,
    },
}

#[derive(Subcommand)]
enum HistoryAction {
    /// Set how many days usage readings are kept (0 stops recording)
    Keep {
        /// Number of days to keep usage readings
        days: u16,
        /// Confirm deleting older readings at once without prompting
        #[arg(long)]
        yes: bool,
    },
    /// Delete saved usage readings and blocked-start reasons
    Clear {
        /// Confirm clearing history without prompting
        #[arg(long)]
        yes: bool,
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

#[derive(Clone, Copy, ValueEnum)]
enum OutcomeArg {
    Open,
    Accepted,
    Confirmed,
    Uncertain,
    Skipped,
    Failed,
    Blocked,
}

impl From<OutcomeArg> for Outcome {
    fn from(arg: OutcomeArg) -> Self {
        match arg {
            OutcomeArg::Open => Self::Open,
            OutcomeArg::Accepted => Self::Accepted,
            OutcomeArg::Confirmed => Self::Confirmed,
            OutcomeArg::Uncertain => Self::Uncertain,
            OutcomeArg::Skipped => Self::Skipped,
            OutcomeArg::Failed => Self::Failed,
            OutcomeArg::Blocked => Self::Blocked,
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
                    return ExitCode::from(output::print_stdout(&rendered) as u8);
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
            app::report_unavailable(reason);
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
        Command::Schedule {
            action,
            message,
            json,
        } => match action {
            None => schedule::show(&app, message, json),
            Some(ScheduleAction::Show {
                message: m,
                json: j,
            }) => schedule::show(&app, message || m, json || j),
            Some(_) if message || json => {
                output::write_stderr(
                    "`--message` and `--json` before a subcommand apply only to `mms schedule show`.\n",
                );
                2
            }
            Some(ScheduleAction::Set {
                subscription,
                allowance,
                edit,
            }) => schedule::set(&app, subscription.into(), allowance.as_deref(), &edit),
            Some(ScheduleAction::Preview {
                subscription,
                allowance,
                edit,
                learn,
                json,
            }) => schedule::preview(
                &app,
                subscription.into(),
                allowance.as_deref(),
                &edit,
                learn,
                json,
            ),
            Some(ScheduleAction::Skip {
                subscription,
                allowance,
            }) => schedule::skip(&app, subscription.into(), allowance.as_deref()),
            Some(ScheduleAction::Unskip {
                subscription,
                allowance,
            }) => schedule::unskip(&app, subscription.into(), allowance.as_deref()),
            Some(ScheduleAction::Off {
                subscription,
                allowance,
                all,
            }) => schedule::off(
                &app,
                subscription.map(Into::into),
                allowance.as_deref(),
                all,
            ),
        },
        Command::Pause => schedule::set_paused(&app, true),
        Command::Resume => schedule::set_paused(&app, false),
        Command::Suggest { json } => suggest::run(&app, json),
        Command::Activity {
            provider,
            outcome,
            from,
            until,
            limit,
            json,
        } => {
            let filter = Filter {
                provider: provider.map(Into::into),
                from,
                until,
                outcome: outcome.map(Into::into),
            };
            activity::run(&app, &filter, limit, json)
        }
        Command::History { action } => match action {
            None => history::show(&app),
            Some(HistoryAction::Keep { days, yes }) => history::keep(&app, days, yes),
            Some(HistoryAction::Clear { yes }) => history::clear(&app, yes),
        },
        Command::Report { output, force } => report::run(&app, output.as_deref(), force),
    };

    app.shut_down();
    if app.interrupted() {
        return ExitCode::from(130);
    }
    ExitCode::from(code as u8)
}
