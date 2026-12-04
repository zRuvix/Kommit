//! Kommit's desktop app. The window lists bots and their activity; a background
//! loop streams new log events to it and runs bots whose files went quiet. The
//! app keeps running in the tray when its window is closed.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};
use kommit_core::config::ConfigFile;
use kommit_core::events::{self, Event, Trigger};
use kommit_core::git::Repository;
use kommit_core::hooks;
use kommit_core::run::{self, QuietTracker};
use kommit_core::{Avatar, Bot, Home, Registry};
use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};

/// Events sent with each bot when the window loads.
const INITIAL_EVENTS: usize = 400;
const POLL: Duration = Duration::from_millis(700);
const QUIET_CHECK: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Running(Mutex<HashSet<String>>);

type CommandResult<T> = std::result::Result<T, String>;

fn fail(error: anyhow::Error) -> String {
    format!("{error:#}")
}

fn home() -> Result<Home> {
    Home::locate()
}

/// A bot as the window sees it.
#[derive(Serialize)]
struct BotView {
    #[serde(flatten)]
    bot: Bot,
    look: Avatar,
    claude_hook: bool,
    running: bool,
    events: Vec<Event>,
}

fn view(home: &Home, bot: &Bot, running: &Running) -> BotView {
    BotView {
        look: bot.avatar(),
        claude_hook: !hooks::claude_hooks(&bot.repo).is_empty(),
        running: running.0.lock().unwrap().contains(&bot.id),
        events: events::read_recent(&home.events_path(&bot.id), INITIAL_EVENTS).unwrap_or_default(),
        bot: bot.clone(),
    }
}

/// The `kommit` command that hooks run: next to the app, on PATH, or in Cargo's bin folder.
fn cli_path() -> Option<PathBuf> {
    let name = if cfg!(windows) { "kommit.exe" } else { "kommit" };
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)));
    let on_path = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .map(|dir| dir.join(name));
    let cargo = std::env::home_dir().map(|home| home.join(".cargo").join("bin").join(name));
    beside
        .into_iter()
        .chain(on_path)
        .chain(cargo)
        .find(|path| path.is_file())
}

fn require_cli() -> Result<PathBuf> {
    cli_path().context(
        "Kommit's hooks need the kommit command. Install it with: cargo install --path crates/kommit-cli",
    )
}

/// Makes the bot's Claude Code hook and the shared Codex hook match the bot list.
fn sync_hooks(registry: &Registry, bot: Option<&Bot>) -> Result<hooks::CodexHook> {
    let cli = require_cli()?;
    if let Some(bot) = bot {
        if bot.triggers.claude {
            hooks::install_claude(&Repository::discover(&bot.repo)?, &cli)?;
        } else {
            hooks::uninstall_claude(&bot.repo)?;
        }
    }
    hooks::sync_codex(registry, &cli)
}

#[tauri::command(async)]
fn list_bots(running: tauri::State<'_, Running>) -> CommandResult<Vec<BotView>> {
    let home = home().map_err(fail)?;
    let registry = Registry::load(&home).map_err(fail)?;
    Ok(registry
        .bots
        .iter()
        .map(|bot| view(&home, bot, &running))
        .collect())
}

#[derive(Serialize)]
struct AddOutcome {
    bot: BotView,
    /// True when Codex needs you to approve the hook in `/hooks`.
    codex_review: bool,
}

#[tauri::command(async)]
fn add_bot(
    dir: String,
    name: Option<String>,
    running: tauri::State<'_, Running>,
) -> CommandResult<AddOutcome> {
    (|| -> Result<AddOutcome> {
        require_cli()?;
        let home = home()?;
        let mut registry = Registry::load(&home)?;
        let bot = registry.add(Path::new(&dir), name.as_deref())?;
        registry.save()?;
        let codex = sync_hooks(&registry, Some(&bot))?;
        Ok(AddOutcome {
            bot: view(&home, &bot, &running),
            codex_review: codex == hooks::CodexHook::Installed,
        })
    })()
    .map_err(fail)
}

/// Fields to change; anything left out stays as it is.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BotPatch {
    name: Option<String>,
    push: Option<bool>,
    claude: Option<bool>,
    codex: Option<bool>,
    quiet: Option<bool>,
    quiet_secs: Option<u64>,
    paused: Option<bool>,
    avatar: Option<Avatar>,
}

#[derive(Serialize)]
struct UpdateOutcome {
    bot: BotView,
    codex_review: bool,
}

#[tauri::command(async)]
fn update_bot(
    id: String,
    patch: BotPatch,
    running: tauri::State<'_, Running>,
) -> CommandResult<UpdateOutcome> {
    (|| -> Result<UpdateOutcome> {
        let home = home()?;
        let mut registry = Registry::load(&home)?;
        let bot = registry.find_mut(&id)?;
        let hooks_change = patch.claude.is_some() || patch.codex.is_some();
        if let Some(name) = patch.name.map(|name| name.trim().to_owned()) {
            anyhow::ensure!(
                !name.is_empty() && name.chars().count() <= 60,
                "Use a name of 1 to 60 characters."
            );
            bot.name = name;
        }
        bot.push = patch.push.unwrap_or(bot.push);
        bot.triggers.claude = patch.claude.unwrap_or(bot.triggers.claude);
        bot.triggers.codex = patch.codex.unwrap_or(bot.triggers.codex);
        bot.triggers.quiet = patch.quiet.unwrap_or(bot.triggers.quiet);
        bot.quiet_secs = patch.quiet_secs.unwrap_or(bot.quiet_secs).clamp(5, 24 * 3600);
        bot.paused = patch.paused.unwrap_or(bot.paused);
        if let Some(avatar) = patch.avatar {
            bot.avatar = Some(avatar);
        }
        let bot = bot.clone();
        registry.save()?;
        let codex = if hooks_change {
            sync_hooks(&registry, Some(&bot))?
        } else {
            hooks::CodexHook::Unchanged
        };
        Ok(UpdateOutcome {
            bot: view(&home, &bot, &running),
            codex_review: codex == hooks::CodexHook::Installed,
        })
    })()
    .map_err(fail)
}

#[tauri::command(async)]
fn remove_bot(id: String) -> CommandResult<()> {
    (|| -> Result<()> {
        let home = home()?;
        let mut registry = Registry::load(&home)?;
        let bot = registry.remove(&id)?;
        registry.save()?;
        hooks::uninstall_claude(&bot.repo)?;
        if let Some(cli) = cli_path() {
            hooks::sync_codex(&registry, &cli)?;
        }
        Ok(())
    })()
    .map_err(fail)
}

/// Starts a run now. Its events reach the window through the log, like any run.
#[tauri::command(async)]
fn run_bot(id: String, app: AppHandle) -> CommandResult<()> {
    let home = home().map_err(fail)?;
    let bot = Registry::load(&home)
        .and_then(|registry| registry.find(&id).cloned())
        .map_err(fail)?;
    start_run(&app, home, bot, Trigger::Manual, |_| {});
    Ok(())
}

fn start_run(
    app: &AppHandle,
    home: Home,
    bot: Bot,
    trigger: Trigger,
    done: impl FnOnce(&Bot) + Send + 'static,
) {
    let app = app.clone();
    app.state::<Running>().0.lock().unwrap().insert(bot.id.clone());
    let _ = app.emit("bot-running", (&bot.id, true));
    thread::spawn(move || {
        let config = ConfigFile::new(None, &home);
        let result = config.and_then(|config| run::run(&home, &config, &bot, trigger, &mut |_| {}));
        if let Err(error) = result {
            let _ = app.emit("app-error", format!("{}: {error:#}", bot.name));
        }
        app.state::<Running>().0.lock().unwrap().remove(&bot.id);
        let _ = app.emit("bot-running", (&bot.id, false));
        done(&bot);
    });
}

#[derive(Serialize)]
struct Overview {
    config_path: String,
    model: Option<String>,
    endpoint: Option<String>,
    api_key: Option<String>,
    problem: Option<String>,
    cli: Option<String>,
    codex_hook: bool,
}

#[tauri::command(async)]
fn overview() -> CommandResult<Overview> {
    let home = home().map_err(fail)?;
    let config = ConfigFile::new(None, &home).map_err(fail)?;
    let check = config.check();
    let codex_hook = hooks::codex_hooks_path()
        .map(|path| !hooks::codex_hooks(&path).is_empty())
        .unwrap_or(false);
    Ok(Overview {
        config_path: config.path().display().to_string(),
        model: check.as_ref().ok().map(|check| check.model.clone()),
        endpoint: check.as_ref().ok().map(|check| check.endpoint.clone()),
        api_key: check.as_ref().ok().map(|check| check.api_key.to_owned()),
        problem: check.err().map(fail),
        cli: cli_path().map(|path| path.display().to_string()),
        codex_hook,
    })
}

#[derive(Clone, Serialize)]
struct NewEvents {
    id: String,
    events: Vec<Event>,
}

/// Follows every bot's log, and runs quiet-trigger bots, until the app exits.
fn background(app: AppHandle) {
    let Ok(home) = home() else { return };
    let mut offsets: HashMap<String, u64> = HashMap::new();
    let mut registry_stamp: Option<SystemTime> = None;
    let mut trackers: HashMap<String, Arc<Mutex<QuietTracker>>> = HashMap::new();
    let mut last_quiet_check = Instant::now() - QUIET_CHECK;
    loop {
        // The CLI can change the bot list too; tell the window to reload.
        let stamp = std::fs::metadata(home.registry_path())
            .and_then(|meta| meta.modified())
            .ok();
        if stamp != registry_stamp {
            if registry_stamp.is_some() {
                let _ = app.emit("bots-changed", ());
            }
            registry_stamp = stamp;
        }
        let bots = Registry::load(&home).map(|registry| registry.bots).unwrap_or_default();
        for bot in &bots {
            let path = home.events_path(&bot.id);
            let offset = *offsets.entry(bot.id.clone()).or_insert_with(|| {
                // Start at the end: the window already loaded what is there.
                std::fs::metadata(&path).map_or(0, |meta| meta.len())
            });
            if let Ok((events, next)) = events::read_from(&path, offset) {
                offsets.insert(bot.id.clone(), next);
                if !events.is_empty() {
                    let _ = app.emit(
                        "bot-events",
                        NewEvents {
                            id: bot.id.clone(),
                            events,
                        },
                    );
                }
            }
        }
        if last_quiet_check.elapsed() >= QUIET_CHECK {
            last_quiet_check = Instant::now();
            check_quiet(&app, &home, &bots, &mut trackers);
        }
        thread::sleep(POLL);
    }
}

fn check_quiet(
    app: &AppHandle,
    home: &Home,
    bots: &[Bot],
    trackers: &mut HashMap<String, Arc<Mutex<QuietTracker>>>,
) {
    trackers.retain(|id, _| bots.iter().any(|bot| &bot.id == id && bot.triggers.quiet));
    for bot in bots.iter().filter(|bot| bot.triggers.quiet && !bot.paused) {
        if app.state::<Running>().0.lock().unwrap().contains(&bot.id) {
            continue;
        }
        let Ok(repo) = Repository::discover(&bot.repo) else {
            continue;
        };
        let Ok(snapshot) = run::snapshot(&repo) else {
            continue;
        };
        let tracker = trackers.entry(bot.id.clone()).or_default().clone();
        let due = tracker.lock().unwrap().observe(
            snapshot,
            now_ms(),
            bot.quiet_secs.saturating_mul(1000),
        );
        if due {
            start_run(app, home.clone(), bot.clone(), Trigger::Quiet, move |bot| {
                // Only edits after this run should fire the bot again.
                if let Ok(snapshot) =
                    Repository::discover(&bot.repo).and_then(|repo| run::snapshot(&repo))
                {
                    tracker.lock().unwrap().settle(snapshot);
                }
            });
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis() as u64)
}

fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Running::default())
        .invoke_handler(tauri::generate_handler![
            list_bots, add_bot, update_bot, remove_bot, run_bot, overview
        ])
        .setup(|app| {
            let open = MenuItem::with_id(app, "open", "Open Kommit", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit Kommit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &quit])?;
            let mut tray = TrayIconBuilder::with_id("kommit")
                .tooltip("Kommit")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => show_window(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_window(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            let handle = app.handle().clone();
            thread::spawn(move || background(handle));
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window keeps the bots running from the tray.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .run(tauri::generate_context!())
        .expect("Kommit could not start");
}
