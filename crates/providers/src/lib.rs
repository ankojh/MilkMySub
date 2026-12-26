//! Finds installed provider CLIs and runs them without a shell.
//!
//! [`Catalog`] is the only source of an [`Executable`], and the process
//! functions accept nothing else. A path from the UI is never run directly.
mod catalog;
mod clock;
mod codex;
mod compatibility;
mod launch;
mod process;
mod search;

pub use catalog::*;
pub use clock::SystemClock;
pub use codex::{Answer, Checked, Codex};
pub use compatibility::*;
pub use launch::{Executable, Kind, Problem};
pub use process::*;
pub use search::Search;
