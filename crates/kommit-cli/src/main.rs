//! `kommit`: manage bots that commit your repositories after coding sessions.

use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::builder::BoolishValueParser;
use clap::{Parser, Subcommand};
use kommit_core::config::ConfigFile;
use kommit_core::docs::{self, DocKind};
use kommit_core::events::{self, Event, EventKind, RunStatus, Trigger};
use kommit_core::git::Repository;
use kommit_core::run::{self, HookOutcome};
use kommit_core::{Bot, Home, Registry, hooks, t3};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Use an alternate config.toml for the model provider
    #[arg(long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Add, list, change, and remove bots
    Bot {
        #[command(subcommand)]
        action: BotAction,
    },
    /// Run a bot now and print what it does
    Run {
        /// Bot id or name
        bot: String,
        /// What started the run
        #[arg(long, default_value = "manual", value_parser = parse_trigger)]
        trigger: Trigger,
    },
    /// Show a bot's recent activity
    Logs {
        bot: String,
        /// Number of events to show
        #[arg(short = 'n', long, default_value_t = 40)]
        count: usize,
    },
    /// Commit whenever a bot's files have been quiet for its quiet period
    Watch {
        bot: String,
        /// Seconds between checks
        #[arg(long, default_value_t = 15, value_name = "SECONDS")]
        interval: u64,
    },
    /// Watch for completed T3 Code turns across enabled bots
    WatchT3,
    /// Write project documents such as README.md, CONTRIBUTING.md, and CHANGELOG.md
    #[command(
        after_help = "Documents: readme, contributing, changelog, code-of-conduct, security, pr-template, or all.\nThe model reads the repository and writes each file; --template writes a starter without it."
    )]
    Docs {
        /// Documents to write
        #[arg(required = true, value_name = "DOC")]
        docs: Vec<String>,
        /// Repository folder (default: the current folder)
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Write a starter template instead of asking the model
        #[arg(long)]
        template: bool,
        /// Replace documents that already exist (the model revises the current text)
        #[arg(long)]
        force: bool,
        /// Print the documents instead of writing them
        #[arg(long)]
        print: bool,
    },
    /// Called by provider Stop hooks; reads the event from stdin
    #[command(hide = true)]
    Hook {
        #[arg(long, value_parser = parse_trigger)]
        agent: Trigger,
    },
    /// Show the model settings, or create a starter config.toml
    Config {
        #[command(subcommand)]
        action: Option<ConfigAction>,
    },
}

#[derive(Subcommand)]
enum BotAction {
    /// Create a bot for the repository in DIR (default: the current folder)
    Add {
        dir: Option<PathBuf>,
        #[arg(long)]
        name: Option<String>,
        /// Push after committing
        #[arg(long)]
        push: bool,
        /// Add a CHANGELOG.md entry with each user-facing commit
        #[arg(long)]
        changelog: bool,
    },
    /// List bots
    List,
    /// Show a bot's settings and hooks
    Show { bot: String },
    /// Change a bot's settings (on/off values)
    Set {
        bot: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, value_parser = BoolishValueParser::new())]
        push: Option<bool>,
        /// Add a CHANGELOG.md entry with each user-facing commit
        #[arg(long, value_parser = BoolishValueParser::new())]
        changelog: Option<bool>,
        /// Run after Claude Code responses
        #[arg(long, value_parser = BoolishValueParser::new())]
        claude: Option<bool>,
        /// Run after Codex responses
        #[arg(long, value_parser = BoolishValueParser::new())]
        codex: Option<bool>,
        /// Run after T3 Code turns (needs `kommit watch-t3` or the app)
        #[arg(long, visible_alias = "t3-code", value_parser = BoolishValueParser::new())]
        t3: Option<bool>,
        /// Run after Grok Build terminal turns
        #[arg(long, visible_alias = "grok-build", value_parser = BoolishValueParser::new())]
        grok: Option<bool>,
        /// Run after Antigravity turns
        #[arg(long, value_parser = BoolishValueParser::new())]
        antigravity: Option<bool>,
        /// Run when files go quiet (needs `kommit watch` or the app)
        #[arg(long, value_parser = BoolishValueParser::new())]
        quiet: Option<bool>,
        #[arg(long, value_name = "SECONDS")]
        quiet_secs: Option<u64>,
        #[arg(long, value_parser = BoolishValueParser::new())]
        paused: Option<bool>,
    },
    /// Remove a bot and its hooks (its logs stay in Kommit's folder)
    Remove { bot: String },
}

#[derive(Subcommand)]
enum ConfigAction {
    /// Create a starter config.toml
    Init,
}

fn parse_trigger(value: &str) -> Result<Trigger, String> {
    Trigger::parse(value).map_err(|error| error.to_string())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Command::Hook { agent } = cli.command {
        // A Stop hook must never fail or block the agent: report and exit 0.
        if let Err(error) = hook(agent) {
            eprintln!("kommit: {error:#}");
        }
        if matches!(agent, Trigger::GrokBuild | Trigger::Antigravity) {
            println!("{{}}");
        }
        return ExitCode::SUCCESS;
    }
    match execute(cli) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("kommit: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn execute(cli: Cli) -> Result<ExitCode> {
    let home = Home::locate()?;
    let config = ConfigFile::new(cli.config, &home)?;
    match cli.command {
        Command::Bot { action } => bot(&home, action)?,
        Command::Run { bot, trigger } => {
            let bot = Registry::load(&home)?.find(&bot)?.clone();
            let status = run::run(&home, &config, &bot, trigger, &mut |event| {
                println!("{}", describe(event));
            })?;
            if status == RunStatus::Failed {
                return Ok(ExitCode::FAILURE);
            }
        }
        Command::Logs { bot, count } => {
            let bot = Registry::load(&home)?.find(&bot)?.clone();
            let path = home.events_path(&bot.id);
            let events = events::read_recent(&path, count)?;
            if events.is_empty() {
                println!("{} has no activity yet.", bot.name);
            }
            for event in &events {
                println!("{}  {}", event.at, describe(event));
            }
        }
        Command::Watch { bot, interval } => {
            let bot = Registry::load(&home)?.find(&bot)?.clone();
            println!(
                "Watching {} every {}s; committing after {}s without edits{}. Press Ctrl+C to stop.",
                bot.repo.display(),
                interval.max(1),
                bot.quiet_secs,
                if bot.push { ", then pushing" } else { "" }
            );
            run::watch(
                &home,
                &config,
                &bot,
                Duration::from_secs(interval.max(1)),
                || true,
                &mut |event| println!("{}", describe(event)),
            )?;
        }
        Command::WatchT3 => watch_t3(&home, &config)?,
        Command::Docs {
            docs,
            dir,
            template,
            force,
            print,
        } => return write_docs(&config, dir, &docs, template, force, print),
        Command::Hook { .. } => unreachable!("handled in main"),
        Command::Config { action } => {
            if let Some(ConfigAction::Init) = action {
                config.init()?;
                println!("Created {}", config.path().display());
                return Ok(ExitCode::SUCCESS);
            }
            println!("File      {}", config.path().display());
            match config.check() {
                Ok(check) => {
                    println!("Model     {}", check.model);
                    println!("Endpoint  {}", check.endpoint);
                    println!("API key   {}", check.api_key);
                }
                Err(error) => println!("Problem   {error:#}"),
            }
            println!("Bots      {}", home.registry_path().display());
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn bot(home: &Home, action: BotAction) -> Result<()> {
    let exe = std::env::current_exe()?;
    let mut registry = Registry::load(home)?;
    match action {
        BotAction::Add {
            dir,
            name,
            push,
            changelog,
        } => {
            let dir = dir.map_or_else(std::env::current_dir, Ok)?;
            let mut bot = registry.add(&dir, name.as_deref())?;
            bot.push = push;
            bot.changelog = changelog;
            *registry.find_mut(&bot.id)? = bot.clone();
            registry.save()?;
            let settings = sync_hooks(&bot, &exe)?;
            println!(
                "Created bot {} ({}) for {}",
                bot.name,
                bot.id,
                bot.repo.display()
            );
            println!(
                "It commits{} after each Claude Code and Codex response{}.",
                if bot.push { " and pushes" } else { "" },
                if bot.changelog {
                    ", adding CHANGELOG.md entries"
                } else {
                    ""
                }
            );
            if let Some(settings) = settings {
                println!("Claude Code hook written to {}", settings.display());
            }
            report_codex(hooks::sync_codex(&registry, &exe)?);
        }
        BotAction::List => {
            if registry.bots.is_empty() {
                println!("No bots yet. Run kommit bot add in a repository.");
            }
            for bot in &registry.bots {
                println!(
                    "{:<20} {:<8} {}{}",
                    bot.id,
                    if bot.paused { "paused" } else { "active" },
                    bot.repo.display(),
                    if bot.push { "  (pushes)" } else { "" }
                );
            }
        }
        BotAction::Show { bot } => {
            let bot = registry.find(&bot)?;
            print_bot(home, bot);
        }
        BotAction::Set {
            bot,
            name,
            push,
            changelog,
            claude,
            codex,
            t3,
            grok,
            antigravity,
            quiet,
            quiet_secs,
            paused,
        } => {
            let entry = registry.find_mut(&bot)?;
            if let Some(name) = name {
                entry.name = name;
            }
            entry.push = push.unwrap_or(entry.push);
            entry.changelog = changelog.unwrap_or(entry.changelog);
            entry.triggers.claude = claude.unwrap_or(entry.triggers.claude);
            entry.triggers.codex = codex.unwrap_or(entry.triggers.codex);
            entry.triggers.t3 = t3.unwrap_or(entry.triggers.t3);
            entry.triggers.grok = grok.unwrap_or(entry.triggers.grok);
            entry.triggers.antigravity = antigravity.unwrap_or(entry.triggers.antigravity);
            entry.triggers.quiet = quiet.unwrap_or(entry.triggers.quiet);
            entry.quiet_secs = quiet_secs.unwrap_or(entry.quiet_secs).max(5);
            entry.paused = paused.unwrap_or(entry.paused);
            let bot = entry.clone();
            for (source, changed) in [
                (Trigger::GrokBuild, grok.is_some()),
                (Trigger::Antigravity, antigravity.is_some()),
            ] {
                if changed {
                    hooks::sync_external(source, &registry, &exe)?;
                }
            }
            registry.save()?;
            sync_hooks(&bot, &exe)?;
            report_codex(hooks::sync_codex(&registry, &exe)?);
            print_bot(home, &bot);
        }
        BotAction::Remove { bot } => {
            let bot = registry.remove(&bot)?;
            for source in [Trigger::GrokBuild, Trigger::Antigravity] {
                if bot.triggers.listens_to(source) {
                    hooks::sync_external(source, &registry, &exe)?;
                }
            }
            registry.save()?;
            let removed = hooks::uninstall_claude(&bot.repo).unwrap_or(0);
            println!(
                "Removed bot {} and {removed} Claude Code hook(s). Its logs are in {}",
                bot.name,
                home.bot_dir(&bot.id).display()
            );
            report_codex(hooks::sync_codex(&registry, &exe)?);
        }
    }
    Ok(())
}

/// Installs or removes the bot's Claude Code hook to match its settings.
fn sync_hooks(bot: &Bot, exe: &std::path::Path) -> Result<Option<PathBuf>> {
    if bot.triggers.claude {
        let repo = Repository::discover(&bot.repo)?;
        Ok(Some(hooks::install_claude(&repo, exe)?))
    } else {
        hooks::uninstall_claude(&bot.repo)?;
        Ok(None)
    }
}

fn report_codex(outcome: hooks::CodexHook) {
    let path = hooks::codex_hooks_path()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    match outcome {
        hooks::CodexHook::Installed => println!(
            "Codex hook written to {path}
Codex runs a new hook only after you approve it: open Codex, type /hooks, and trust the Kommit Stop hook."
        ),
        hooks::CodexHook::Removed => println!("No bot listens to Codex now; removed the hook from {path}"),
        hooks::CodexHook::NoCodex => println!("Codex isn't set up on this machine, so no Codex hook was added."),
        hooks::CodexHook::Unchanged | hooks::CodexHook::NotNeeded => {}
    }
}

fn print_bot(home: &Home, bot: &Bot) {
    let on = |value: bool| if value { "on" } else { "off" };
    println!("{} ({})", bot.name, bot.id);
    println!("  Repository  {}", bot.repo.display());
    println!(
        "  Status      {}",
        if bot.paused { "paused" } else { "active" }
    );
    println!("  Push        {}", on(bot.push));
    println!(
        "  Changelog   {}",
        if bot.changelog {
            "on (adds CHANGELOG.md entries to user-facing commits)"
        } else {
            "off"
        }
    );
    println!(
        "  Triggers    claude {}, codex {}, t3-code {}, grok-build {}, antigravity {}, quiet {} ({}s)",
        on(bot.triggers.claude),
        on(bot.triggers.codex),
        on(bot.triggers.t3),
        on(bot.triggers.grok),
        on(bot.triggers.antigravity),
        on(bot.triggers.quiet),
        bot.quiet_secs
    );
    let installed = hooks::claude_hooks(&bot.repo);
    println!(
        "  Claude hook {}",
        if installed.is_empty() {
            "not installed"
        } else {
            "installed"
        }
    );
    let codex = hooks::codex_hooks_path()
        .map(|path| hooks::codex_hooks(&path))
        .unwrap_or_default();
    println!(
        "  Codex hook  {}",
        if codex.is_empty() {
            "not installed"
        } else {
            "installed (shared by all bots; approve it once in Codex /hooks)"
        }
    );
    for source in [Trigger::GrokBuild, Trigger::Antigravity] {
        if bot.triggers.listens_to(source) {
            println!(
                "  {} hook  {}",
                source.label(),
                if hooks::external_hook_installed(source) {
                    "installed"
                } else {
                    "missing"
                }
            );
        }
    }
    if bot.triggers.t3 {
        println!(
            "  T3 Code     {}",
            if t3::cli_path().is_some() {
                "CLI found. Use the desktop app or kommit watch-t3."
            } else {
                "CLI missing."
            }
        );
    }
    println!("  Log         {}", home.events_path(&bot.id).display());
}

/// `kommit docs`: writes each requested document, carrying on past failures.
fn write_docs(
    config: &ConfigFile,
    dir: Option<PathBuf>,
    names: &[String],
    template: bool,
    force: bool,
    print: bool,
) -> Result<ExitCode> {
    let mut kinds = Vec::new();
    for name in names {
        let wanted = if name.eq_ignore_ascii_case("all") {
            DocKind::ALL.to_vec()
        } else {
            vec![DocKind::parse(name)?]
        };
        for kind in wanted {
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
    }
    let dir = dir.map_or_else(std::env::current_dir, Ok)?;
    let repo = Repository::discover(&dir)
        .with_context(|| format!("{} is not inside a Git repository.", dir.display()))?;
    let mut failed = false;
    for kind in kinds {
        let path = kind.path();
        if !print && !force && repo.root().join(path).exists() {
            println!("Skipped {path}: it already exists. Pass --force to rewrite it.");
            continue;
        }
        let text = if template {
            Ok(docs::template(&repo, kind))
        } else {
            println!("Writing {path}...");
            docs::write(config, &repo, kind, &mut |name, summary| {
                println!("  > {name}  {summary}");
            })
        };
        let outcome = text.and_then(|text| {
            if print {
                println!("{}", text.trim_end());
                Ok(None)
            } else {
                docs::save(&repo, kind, &text, force).map(Some)
            }
        });
        match outcome {
            Ok(Some(saved)) => println!("Wrote {}", saved.display()),
            Ok(None) => {}
            Err(error) => {
                eprintln!("kommit: {path}: {error:#}");
                failed = true;
            }
        }
    }
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn watch_t3(home: &Home, config: &ConfigFile) -> Result<()> {
    t3::cli_path().context("Install the T3 Code host CLI before starting the watcher.")?;
    let exe = std::env::current_exe()?;
    let config_path = if config.explicit() {
        Some(
            config
                .path()
                .to_str()
                .context("The config path must be UTF-8.")?,
        )
    } else {
        None
    };
    let mut watcher = t3::Watcher::default();
    let mut last_error = None;
    println!("Watching T3 Code for enabled bots. Press Ctrl+C to stop.");
    loop {
        let error = watcher
            .poll(home, |bot| {
                let mut args = vec!["run", &bot.id, "--trigger", Trigger::T3Code.name()];
                if let Some(path) = config_path {
                    args.extend(["--config", path]);
                }
                run::spawn_background(&exe, &args)
            })
            .err()
            .map(|error| format!("{error:#}"));
        if error != last_error {
            if let Some(error) = &error {
                eprintln!("kommit: {error}");
            }
            last_error = error;
        }
        std::thread::sleep(t3::INTERVAL);
    }
}

fn hook(agent: Trigger) -> Result<()> {
    let home = Home::locate()?;
    let mut input = Vec::new();
    std::io::stdin()
        .take(1024 * 1024)
        .read_to_end(&mut input)
        .context("Could not read the hook event")?;
    let exe = std::env::current_exe()?;
    let outcome = run::handle_hook(&home, agent, &input, |bot| {
        run::spawn_background(&exe, &["run", &bot.id, "--trigger", agent.name()])
    })?;
    if let HookOutcome::Ignored(reason) = outcome {
        eprintln!("kommit: skipped ({reason})");
    }
    Ok(())
}

/// One line describing an event.
fn describe(event: &Event) -> String {
    match &event.kind {
        EventKind::RunStarted {
            trigger, branch, ..
        } => format!(
            "Run started by {} on {}",
            trigger.name(),
            branch.as_deref().unwrap_or("unknown branch")
        ),
        EventKind::Tool { name, summary } => format!("> {name}  {summary}").trim_end().to_owned(),
        EventKind::ToolFailed { name, error } => format!("  {name} failed: {error}"),
        EventKind::Commit { sha, subject } => {
            format!("Committed {} {subject}", &sha[..sha.len().min(7)])
        }
        EventKind::Push { ok: true, detail } => format!("Pushed: {detail}"),
        EventKind::Push { ok: false, detail } => format!("Push failed: {detail}"),
        EventKind::Report { text } => text.clone(),
        EventKind::Skipped { trigger, reason } => {
            format!("Skipped a {} trigger: {reason}", trigger.name())
        }
        EventKind::RunFinished {
            status,
            commits,
            error,
        } => match (status, error) {
            (RunStatus::Committed, _) => format!("Finished: {commits} commit(s)"),
            (RunStatus::Nothing, _) => "Finished: nothing committed".into(),
            (RunStatus::Failed, Some(error)) => format!("Failed: {error}"),
            (RunStatus::Failed, None) => "Failed".into(),
        },
    }
}
