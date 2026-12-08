//! Kommit's bot engine.
//!
//! A bot watches one repository. When Claude Code or Codex finishes a response
//! there (or the files go quiet), the bot reads the agent's final answer, commits
//! the changes with a model-written message, and pushes if its push switch is on.
//! Every step is appended to the bot's event log, which the desktop app shows.
//!
//! A bot can also keep CHANGELOG.md up to date as it commits, and [`docs`]
//! writes project documents such as README.md and CONTRIBUTING.md.

mod agent;
pub mod bot;
pub mod changelog;
pub mod config;
pub mod docs;
pub mod events;
pub mod git;
pub mod hooks;
mod model;
mod prompt;
pub mod run;
pub mod t3;
#[cfg(test)]
mod testing;
mod time;
mod tools;

pub use bot::{Avatar, Bot, Home, Registry};
pub use events::{Event, EventKind, RunStatus, Trigger};
