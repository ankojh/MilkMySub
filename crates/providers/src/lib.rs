//! Finds installed provider CLIs and runs them without a shell.
//!
//! [`Catalog`] is the only source of an [`Executable`], and the process
//! functions accept nothing else. A path from the UI is never run directly.
mod catalog;
mod check;
mod claude;
mod clock;
mod codex;
mod compatibility;
mod launch;
mod opencode;
mod process;
mod samples;
mod search;
mod start;
mod status_line;
mod values;

pub use catalog::*;
pub use check::{Answer, Checked};
pub use claude::{Claude, NoLimits};
pub use clock::SystemClock;
pub use codex::Codex;
pub use compatibility::*;
pub use launch::{Executable, Kind, Problem};
pub use opencode::{Listed, OpenCode, go_meters};
pub use process::*;
pub use samples::pass_limits;
pub use search::Search;
pub use status_line::{Change, Installed, Manual, Refused, Setup, StatusLine};
