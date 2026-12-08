use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use kommit_core::config::ConfigFile;
use kommit_core::events;
use kommit_core::git::{Diff, DiffFormat, Repository};
use kommit_core::run::{self, QuietTracker};
use kommit_core::{Avatar, Bot, Event, Home, Registry, RunStatus, Trigger, hooks, t3};
use rune::AppHandle;
use serde::{Deserialize, Serialize};

use crate::state::State;

const POLL: Duration = Duration::from_millis(800);
const QUIET_POLL: Duration = Duration::from_secs(5);
const EVENTS: usize = 320;
const DIFF_LIMIT: usize = 48 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub reduced_motion: bool,
    pub close_to_tray: bool,
    pub show_git_steps: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            reduced_motion: false,
            close_to_tray: true,
            show_git_steps: false,
        }
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct BotView {
    pub bot: Bot,
    pub events: Vec<Event>,
    pub running: bool,
    pub claude_hook: bool,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Setup {
    pub model: String,
    pub endpoint: String,
    pub key_status: String,
    pub config_path: PathBuf,
    pub problem: Option<String>,
    pub cli: Option<PathBuf>,
    pub codex_hook: bool,
    pub grok_hook: bool,
    pub antigravity_hook: bool,
    pub t3_cli: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiffScope {
    Working,
    Staged,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Changes {
    pub branch: String,
    pub patch: String,
    pub path_count: usize,
}

#[derive(Clone)]
pub(crate) enum Edit {
    Name(String),
    Push,
    Changelog,
    Claude,
    Codex,
    T3Code,
    GrokBuild,
    Antigravity,
    Quiet,
    Pause,
    QuietSeconds(u64),
    Shape(&'static str),
    Color(&'static str),
}

pub(crate) enum Request {
    Refresh,
    Add(PathBuf),
    Edit(String, Edit),
    ReinstallHooks(String),
    Remove(String),
    Run(String),
    T3Finished(String),
    Diff(String, DiffScope),
    SavePreferences(Preferences),
    OpenConfig,
    Open(PathBuf),
    Finished(String, Result<RunStatus>),
}

pub(crate) fn start(app: AppHandle<State>) -> Sender<Request> {
    let (tx, rx) = mpsc::channel();
    let worker_tx = tx.clone();
    thread::spawn(move || {
        let result = Home::locate().and_then(|home| {
            let config = ConfigFile::new(None, &home)?;
            watch_t3(home.clone(), worker_tx.clone(), app.clone());
            let mut worker = Worker {
                home,
                config,
                app: app.clone(),
                tx: worker_tx,
                active: HashSet::new(),
                trackers: HashMap::new(),
                logs: HashMap::new(),
                last_bots: None,
                last_setup: None,
            };
            match worker.load_preferences() {
                Ok(preferences) => app.update(move |s, _| s.preferences = preferences),
                Err(error) => worker.notice(
                    format!("Could not read desktop preferences. {error:#}"),
                    true,
                ),
            }
            worker.listen(rx);
            Ok(())
        });
        if let Err(error) = result {
            app.update(move |s, _| {
                s.loading = false;
                s.set_notice(format!("{error:#}"), true);
            });
        }
    });
    tx
}

fn watch_t3(home: Home, tx: Sender<Request>, app: AppHandle<State>) {
    thread::spawn(move || {
        let mut watcher = t3::Watcher::default();
        let mut last_error = None;
        loop {
            let error = watcher
                .poll(&home, |bot| {
                    tx.send(Request::T3Finished(bot.id.clone()))
                        .context("The desktop worker stopped.")
                })
                .err()
                .map(|error| format!("{error:#}"));
            if error != last_error {
                if let Some(notice) = error.clone() {
                    app.update(move |s, _| {
                        s.set_notice(notice, true);
                    });
                }
                last_error = error;
            }
            thread::sleep(t3::INTERVAL);
        }
    });
}

type LogStamp = Option<(SystemTime, u64)>;

struct Worker {
    home: Home,
    config: ConfigFile,
    app: AppHandle<State>,
    tx: Sender<Request>,
    active: HashSet<String>,
    trackers: HashMap<String, QuietTracker>,
    logs: HashMap<String, (LogStamp, Vec<Event>)>,
    last_bots: Option<Vec<BotView>>,
    last_setup: Option<Setup>,
}

impl Worker {
    fn listen(&mut self, rx: Receiver<Request>) {
        let mut refresh = Instant::now();
        let mut quiet_check = refresh;
        loop {
            if Instant::now() >= refresh {
                if let Err(error) = self.refresh() {
                    let message = format!("Could not load bots. {error:#}");
                    self.app.update_if(move |s, _| {
                        s.loading = false;
                        s.set_notice(message, true)
                    });
                }
                refresh = Instant::now() + POLL;
            }
            if Instant::now() >= quiet_check {
                self.check_quiet();
                quiet_check = Instant::now() + QUIET_POLL;
            }
            match rx.recv_timeout(refresh.saturating_duration_since(Instant::now())) {
                Ok(request) => {
                    if let Err(error) = self.handle(request) {
                        self.notice(format!("{error:#}"), true);
                    }
                    refresh = Instant::now();
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    }

    fn refresh(&mut self) -> Result<()> {
        let registry = Registry::load(&self.home)?;
        let mut bots = Vec::with_capacity(registry.bots.len());
        self.logs
            .retain(|id, _| registry.bots.iter().any(|bot| &bot.id == id));
        for bot in registry.bots {
            let path = self.home.events_path(&bot.id);
            let stamp = fs::metadata(&path)
                .ok()
                .and_then(|meta| Some((meta.modified().ok()?, meta.len())));
            let cached = self.logs.entry(bot.id.clone()).or_default();
            if cached.0 != stamp {
                *cached = (stamp, events::read_recent(&path, EVENTS)?);
            }
            bots.push(BotView {
                running: self.active.contains(&bot.id) || is_running(&self.home, &bot),
                claude_hook: bot.triggers.claude && !hooks::claude_hooks(&bot.repo).is_empty(),
                events: cached.1.clone(),
                bot,
            });
        }
        if self.last_bots.as_ref() != Some(&bots) {
            self.last_bots = Some(bots.clone());
            self.app.update(move |state, _| state.replace_bots(bots));
        }
        let setup = self.setup();
        if self.last_setup.as_ref() != Some(&setup) {
            self.last_setup = Some(setup.clone());
            self.app.update(move |state, _| state.setup = setup);
        }
        Ok(())
    }

    fn setup(&self) -> Setup {
        let mut setup = Setup {
            config_path: self.config.path().to_owned(),
            cli: cli_path(),
            codex_hook: hooks::codex_hooks_path()
                .is_ok_and(|path| !hooks::codex_hooks(&path).is_empty()),
            grok_hook: hooks::external_hook_installed(Trigger::GrokBuild),
            antigravity_hook: hooks::external_hook_installed(Trigger::Antigravity),
            t3_cli: t3::cli_path().is_some(),
            ..Setup::default()
        };
        match self.config.check() {
            Ok(check) => {
                setup.model = check.model;
                setup.endpoint = check.endpoint;
                setup.key_status = check.api_key.to_owned();
            }
            Err(error) => setup.problem = Some(format!("{error:#}")),
        }
        setup
    }

    fn handle(&mut self, request: Request) -> Result<()> {
        match request {
            Request::Refresh => {
                self.logs.clear();
            }
            Request::Add(path) => self.add(&path)?,
            Request::Edit(id, edit) => self.edit(&id, edit)?,
            Request::ReinstallHooks(id) => {
                let registry = Registry::load(&self.home)?;
                let review = sync_hooks(&registry, registry.find(&id)?)?;
                self.hook_notice(review, "Hooks refreshed.");
            }
            Request::Remove(id) => self.remove(&id)?,
            Request::Run(id) => {
                let registry = Registry::load(&self.home)?;
                let bot = registry.find(&id)?;
                ensure!(!bot.paused, "Resume this bot before running it.");
                ensure!(
                    !is_running(&self.home, bot),
                    "This bot is already committing."
                );
                self.start_run(bot.clone(), Trigger::Manual);
            }
            Request::T3Finished(id) => {
                let registry = Registry::load(&self.home)?;
                if let Ok(bot) = registry.find(&id)
                    && bot.triggers.t3
                    && !bot.paused
                {
                    if self.active.contains(&bot.id) {
                        fs::write(self.home.bot_dir(&bot.id).join("run.pending"), [])?;
                    } else {
                        self.start_run(bot.clone(), Trigger::T3Code);
                    }
                }
            }
            Request::Diff(id, scope) => {
                let result = Registry::load(&self.home)
                    .and_then(|registry| read_changes(registry.find(&id)?, scope))
                    .map_err(|error| format!("{error:#}"));
                self.app
                    .update(move |s, _| s.show_changes(id, scope, result));
            }
            Request::SavePreferences(prefs) => self.save_preferences(prefs)?,
            Request::OpenConfig => {
                if !self.config.path().exists() {
                    self.config.init()?;
                }
                open_path(self.config.path())?;
            }
            Request::Open(path) => open_path(&path)?,
            Request::Finished(id, result) => {
                self.active.remove(&id);
                if let Err(error) = result {
                    self.notice(format!("Bot run failed. {error:#}"), true);
                }
                if let Some(tracker) = self.trackers.get_mut(&id)
                    && let Ok(registry) = Registry::load(&self.home)
                    && let Ok(repo) = registry
                        .find(&id)
                        .and_then(|bot| Repository::discover(&bot.repo))
                    && let Ok(snapshot) = run::snapshot(&repo)
                {
                    tracker.settle(snapshot);
                }
            }
        }
        Ok(())
    }

    fn add(&self, path: &Path) -> Result<()> {
        let mut registry = Registry::load(&self.home)?;
        let mut bot = registry.add(path, None)?;
        bot.avatar = Some(crate::avatar::new_look(registry.bots.len() - 1));
        *registry.find_mut(&bot.id)? = bot.clone();
        let review = sync_hooks(&registry, &bot)?;
        registry.save()?;
        let id = bot.id;
        self.app
            .update(move |state, _| state.pending_selection = Some(id));
        self.hook_notice(review, "Repository added.");
        Ok(())
    }

    fn edit(&self, id: &str, edit: Edit) -> Result<()> {
        let mut registry = Registry::load(&self.home)?;
        let bot = registry.find_mut(id)?;
        let hooks_changed = matches!(edit, Edit::Claude | Edit::Codex);
        let external_hook = match edit {
            Edit::GrokBuild => Some(Trigger::GrokBuild),
            Edit::Antigravity => Some(Trigger::Antigravity),
            _ => None,
        };
        match edit {
            Edit::Name(name) => {
                let name = name.trim();
                ensure!(
                    !name.is_empty() && name.chars().count() <= 60,
                    "Use a name of 1 to 60 characters."
                );
                bot.name = name.to_owned();
            }
            Edit::Push => bot.push = !bot.push,
            Edit::Changelog => bot.changelog = !bot.changelog,
            Edit::Claude => bot.triggers.claude = !bot.triggers.claude,
            Edit::Codex => bot.triggers.codex = !bot.triggers.codex,
            Edit::T3Code => bot.triggers.t3 = !bot.triggers.t3,
            Edit::GrokBuild => bot.triggers.grok = !bot.triggers.grok,
            Edit::Antigravity => bot.triggers.antigravity = !bot.triggers.antigravity,
            Edit::Quiet => bot.triggers.quiet = !bot.triggers.quiet,
            Edit::Pause => bot.paused = !bot.paused,
            Edit::QuietSeconds(seconds) => bot.quiet_secs = seconds.clamp(5, 86_400),
            Edit::Shape(shape) => {
                let look = crate::avatar::modern_look(bot.avatar());
                bot.avatar = Some(Avatar {
                    shape: shape.into(),
                    ..look
                });
            }
            Edit::Color(color) => {
                let look = crate::avatar::modern_look(bot.avatar());
                bot.avatar = Some(Avatar {
                    color: color.into(),
                    ..look
                });
            }
        }
        let bot = bot.clone();
        if let Some(source) = external_hook {
            hooks::sync_external(source, &registry, &require_cli()?)?;
        }
        if hooks_changed {
            let review = sync_hooks(&registry, &bot)?;
            self.hook_notice(review, "Trigger settings saved.");
        }
        registry.save()
    }

    fn remove(&self, id: &str) -> Result<()> {
        let mut registry = Registry::load(&self.home)?;
        let bot = registry.remove(id)?;
        ensure!(
            !is_running(&self.home, &bot),
            "Wait for this bot's run to finish before removing it."
        );
        if bot.repo.is_dir() {
            hooks::uninstall_claude(&bot.repo)?;
        }
        if !registry.bots.iter().any(|bot| bot.triggers.codex) {
            hooks::uninstall_codex(&hooks::codex_hooks_path()?)?;
        }
        for source in [Trigger::GrokBuild, Trigger::Antigravity] {
            if bot.triggers.listens_to(source) {
                hooks::sync_external(source, &registry, &require_cli()?)?;
            }
        }
        registry.save()?;
        self.notice(format!("Removed {}.", bot.name), false);
        Ok(())
    }

    fn check_quiet(&mut self) {
        let Ok(registry) = Registry::load(&self.home) else {
            return;
        };
        self.trackers.retain(|id, _| {
            registry
                .bots
                .iter()
                .any(|bot| &bot.id == id && bot.triggers.quiet && !bot.paused)
        });
        for bot in registry
            .bots
            .into_iter()
            .filter(|bot| bot.triggers.quiet && !bot.paused)
        {
            if self.active.contains(&bot.id) || is_running(&self.home, &bot) {
                continue;
            }
            let Ok(snapshot) =
                Repository::discover(&bot.repo).and_then(|repo| run::snapshot(&repo))
            else {
                continue;
            };
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            if self.trackers.entry(bot.id.clone()).or_default().observe(
                snapshot,
                now,
                bot.quiet_secs.saturating_mul(1000),
            ) {
                self.start_run(bot, Trigger::Quiet);
            }
        }
    }

    fn start_run(&mut self, bot: Bot, trigger: Trigger) {
        if !self.active.insert(bot.id.clone()) {
            return;
        }
        let (home, config, tx) = (self.home.clone(), self.config.clone(), self.tx.clone());
        thread::spawn(move || {
            let result = run::run(&home, &config, &bot, trigger, &mut |_| {});
            let _ = tx.send(Request::Finished(bot.id, result));
        });
    }

    fn load_preferences(&self) -> Result<Preferences> {
        match fs::read(self.home.root().join("desktop.json")) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(Preferences::default())
            }
            Err(error) => Err(error.into()),
        }
    }

    fn save_preferences(&self, prefs: Preferences) -> Result<()> {
        fs::create_dir_all(self.home.root())?;
        let temp = self
            .home
            .root()
            .join(format!("desktop-{}.tmp", std::process::id()));
        fs::write(&temp, serde_json::to_vec_pretty(&prefs)?)?;
        fs::rename(&temp, self.home.root().join("desktop.json"))?;
        Ok(())
    }

    fn hook_notice(&self, review: hooks::CodexHook, fallback: &str) {
        match review {
            hooks::CodexHook::Installed => self.notice(
                "Codex hook updated. Approve it in Codex with /hooks.".into(),
                false,
            ),
            hooks::CodexHook::NoCodex => self.notice(
                format!("{fallback} Set up Codex to enable its hook."),
                false,
            ),
            _ => self.notice(fallback.to_owned(), false),
        }
    }

    fn notice(&self, message: String, error: bool) {
        self.app.update(move |s, _| {
            s.set_notice(message, error);
        });
    }
}

fn sync_hooks(registry: &Registry, bot: &Bot) -> Result<hooks::CodexHook> {
    let cli = require_cli()?;
    if bot.triggers.claude {
        hooks::install_claude(&Repository::discover(&bot.repo)?, &cli)?;
    } else {
        hooks::uninstall_claude(&bot.repo)?;
    }
    for source in [Trigger::GrokBuild, Trigger::Antigravity] {
        if bot.triggers.listens_to(source) {
            hooks::sync_external(source, registry, &cli)?;
        }
    }
    hooks::sync_codex(registry, &cli)
}

fn require_cli() -> Result<PathBuf> {
    cli_path().context(
        "Install the Kommit CLI to manage agent hooks: cargo install --path crates/kommit-cli",
    )
}

fn cli_path() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "kommit.exe"
    } else {
        "kommit"
    };
    let beside = std::env::current_exe()
        .ok()
        .and_then(|path| Some(path.parent()?.join(name)));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let cargo = std::env::home_dir().map(|path| path.join(".cargo").join("bin").join(name));
    beside
        .into_iter()
        .chain(std::env::split_paths(&path).map(|dir| dir.join(name)))
        .chain(cargo)
        .find(|path| path.is_file())
}

fn is_running(home: &Home, bot: &Bot) -> bool {
    fs::metadata(home.bot_dir(&bot.id).join("run.lock"))
        .and_then(|meta| meta.modified())
        .is_ok_and(|time| time.elapsed().unwrap_or_default() < Duration::from_secs(20 * 60))
}

fn read_changes(bot: &Bot, scope: DiffScope) -> Result<Changes> {
    let repo = Repository::discover(&bot.repo)?;
    let kind = match scope {
        DiffScope::Working => Diff::Working,
        DiffScope::Staged => Diff::Staged,
    };
    Ok(Changes {
        branch: repo.branch()?,
        path_count: repo.changed_paths()?.len(),
        patch: repo.scoped_diff(kind, DiffFormat::Patch, None, DIFF_LIMIT)?,
    })
}

fn open_path(path: &Path) -> Result<()> {
    ensure!(path.exists(), "{} no longer exists.", path.display());
    let mut command = if cfg!(windows) {
        Command::new(if path.is_dir() {
            "explorer.exe"
        } else {
            "notepad.exe"
        })
    } else if cfg!(target_os = "macos") {
        let mut open = Command::new("open");
        if path.is_file() {
            open.arg("-t");
        }
        open
    } else {
        Command::new("xdg-open")
    };
    command
        .arg(path)
        .spawn()
        .with_context(|| format!("Could not open {}", path.display()))?;
    Ok(())
}
