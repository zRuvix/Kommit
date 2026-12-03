mod screen;
mod session;
mod terminal;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};

use crate::config::ConfigFile;
use session::Session;
use terminal::Console;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Use an alternate TOML configuration file
    #[arg(long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,
    /// Use line-oriented output for interactive chat
    #[arg(long, global = true)]
    plain: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Start the interactive GitBot chat
    Chat,
    /// Show the branch and changed files locally
    Status,
    /// List the Git tools available to chat
    Tools,
    /// Show settings or create the starter configuration
    Config {
        #[command(subcommand)]
        action: Option<ConfigAction>,
    },
    /// Draft a commit from staged changes, then ask before committing
    Commit,
    /// Preview a pull request description
    Pr {
        /// Print the PR draft in the terminal
        #[arg(long)]
        preview: bool,
        /// Base branch or commit (defaults to origin/HEAD, main, or master)
        #[arg(long)]
        base: Option<String>,
    },
}

#[derive(Subcommand)]
enum ConfigAction {
    /// Create a starter config.toml
    Init,
}

fn execute() -> Result<()> {
    let cli = Cli::parse();
    let config_file = ConfigFile::new(cli.config)?;
    if let Some(Command::Config {
        action: Some(ConfigAction::Init),
    }) = cli.command
    {
        config_file.init()?;
        terminal::muted(&format!("Created {}", config_file.path().display()));
        return Ok(());
    }
    let mut session = Session::new(config_file)?;
    match cli.command {
        None | Some(Command::Chat) => session.interactive(&mut Console::chat(cli.plain)),
        Some(Command::Status) => session.status(&mut Console::plain()),
        Some(Command::Tools) => session.show_tools(&mut Console::plain()),
        Some(Command::Config { .. }) => session.config(&mut Console::plain()),
        Some(Command::Commit) => session.commit(&mut Console::plain()),
        Some(Command::Pr { preview, base }) => {
            ensure!(preview, "Use gitbot pr --preview to draft a pull request.");
            session.pr(base.as_deref(), &mut Console::plain())
        }
    }
}

pub fn run() -> ExitCode {
    match execute() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            terminal::error(&error);
            ExitCode::FAILURE
        }
    }
}
