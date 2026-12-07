//! Kommit's bot engine.
//!
//! A bot watches one repository. When Claude Code or Codex finishes a response
//! there (or the files go quiet), the bot reads the agent's final answer, commits
//! the changes with a model-written message, and pushes if its push switch is on.
//! Every step is appended to the bot's event log, which the desktop app shows.

mod agent;
pub mod bot;
pub mod config;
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
