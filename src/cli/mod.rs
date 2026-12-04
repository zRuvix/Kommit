mod auto;
mod hook;
mod markdown;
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
    /// Start the interactive Kommit chat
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
    /// Commit the current changes on its own, in logical commits, without asking
    Auto {
        /// Push the current branch after committing
        #[arg(long)]
        push: bool,
        /// Repository to commit in (defaults to the current directory)
        #[arg(long, value_name = "DIR")]
        dir: Option<PathBuf>,
        /// Read a Claude Code Stop hook event from stdin and commit in the background
        #[arg(long)]
        from_hook: bool,
    },
    /// Watch a repository and commit after files stop changing
    Watch {
        /// Push the current branch after committing
        #[arg(long)]
        push: bool,
        /// Repository to watch (defaults to the current directory)
        #[arg(long, value_name = "DIR")]
        dir: Option<PathBuf>,
        /// Seconds without edits before committing
        #[arg(long, default_value_t = 120, value_name = "SECONDS")]
        quiet: u64,
        /// Seconds between checks
        #[arg(long, default_value_t = 15, value_name = "SECONDS")]
        interval: u64,
    },
    /// Commit (and push) automatically after each Claude Code response in this project
    Hook {
        #[command(subcommand)]
        action: Option<HookAction>,
    },
}

#[derive(Subcommand)]
enum HookAction {
    /// Add the Claude Code Stop hook to this project's .claude/settings.local.json
    Install {
        /// Also push after committing
        #[arg(long)]
        push: bool,
    },
    /// Remove Kommit's Stop hook from this project
    Uninstall,
    /// Show whether the hook is installed and recent automatic runs
    Status,
}

#[derive(Subcommand)]
enum ConfigAction {
    /// Create a starter config.toml
    Init,
}

fn execute() -> Result<()> {
    let cli = Cli::parse();
    let config_file = ConfigFile::new(cli.config.clone())?;
    if let Some(Command::Config {
        action: Some(ConfigAction::Init),
    }) = cli.command
    {
        config_file.init()?;
        terminal::muted(&format!("Created {}", config_file.path().display()));
        return Ok(());
    }
    match cli.command {
        Some(Command::Auto {
            push,
            dir,
            from_hook: true,
        }) => {
            let _ = dir;
            auto::from_hook(push, cli.config);
            return Ok(());
        }
        Some(Command::Auto { push, dir, .. }) => {
            return auto::run(&auto::AutoOptions {
                push,
                dir: dir.map_or_else(std::env::current_dir, Ok)?,
                config: cli.config,
                echo: true,
            });
        }
        Some(Command::Watch {
            push,
            dir,
            quiet,
            interval,
        }) => {
            return auto::watch(
                &auto::AutoOptions {
                    push,
                    dir: dir.map_or_else(std::env::current_dir, Ok)?,
                    config: cli.config,
                    echo: true,
                },
                std::time::Duration::from_secs(interval.max(1)),
                std::time::Duration::from_secs(quiet),
            );
        }
        Some(Command::Hook { action }) => {
            let report = match action.unwrap_or(HookAction::Status) {
                HookAction::Install { push } => hook::install(push, cli.config.as_deref())?,
                HookAction::Uninstall => hook::uninstall()?,
                HookAction::Status => hook::status()?,
            };
            println!("{report}");
            return Ok(());
        }
        _ => {}
    }
    let mut session = Session::new(config_file)?;
    match cli.command {
        None | Some(Command::Chat) => session.interactive(&mut Console::chat(cli.plain)),
        Some(Command::Status) => session.status(&mut Console::plain()),
        Some(Command::Tools) => session.show_tools(&mut Console::plain()),
        Some(Command::Config { .. }) => session.config(&mut Console::plain()),
        Some(Command::Commit) => session.commit(&mut Console::plain()),
        Some(Command::Pr { preview, base }) => {
            ensure!(preview, "Use kommit pr --preview to draft a pull request.");
            session.pr(base.as_deref(), &mut Console::plain())
        }
        Some(Command::Auto { .. } | Command::Watch { .. } | Command::Hook { .. }) => {
            unreachable!("handled above")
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
