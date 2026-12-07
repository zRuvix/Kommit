#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod activity;
mod avatar;
mod desktop;
mod settings;
mod state;
mod theme;
mod ui;

use rune::{
    App, AppHandle, AppSpec, CloseResponse, ColorScheme, Tray, TrayEvent, TrayIcon, TrayItem,
    TraySpec,
};

use crate::state::{Page, SettingsPane, State};

const APP_ICON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/kommit.png"));
const TRAY_ICON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/kommit-tray.png"));

fn main() {
    rune::set_app_id("com.ruvix.kommit");
    if let Err(error) = rune::set_app_icon(APP_ICON) {
        eprintln!("Kommit application icon unavailable: {error}");
    }
    let spec = AppSpec {
        min_size: Some((760.0, 520.0)),
        scenes: &[
            ("activity", |s| *s = state::sample()),
            ("working", |s| {
                *s = state::sample();
                s.bots[0].running = true;
            }),
            ("bots", |s| {
                *s = state::sample();
                s.manage();
            }),
            ("agents", |s| {
                *s = state::sample();
                s.open_settings(SettingsPane::Agents);
            }),
            ("appearance", |s| {
                *s = state::sample();
                s.open_settings(SettingsPane::Appearance);
            }),
            ("changes", |s| {
                *s = state::sample();
                s.changes = Some(desktop::DiffScope::Working);
                s.diff = Some(Ok(desktop::Changes {
                    branch: "main".into(), path_count: 1,
                    patch: "diff --git a/README.md b/README.md\n@@ -1,2 +1,2 @@\n # Kommit\n-Open the activity view.\n+Open Activity to find recent commits.\n".into(),
                }));
            }),
            ("desktop", |s| {
                *s = state::sample();
                s.manage();
                s.settings = SettingsPane::Desktop;
            }),
            ("provider", |s| {
                *s = state::sample();
                s.manage();
                s.settings = SettingsPane::Provider;
            }),
            ("empty", |s| s.loading = false),
        ],
        on_key: Some(keyboard_shortcut),
        ..AppSpec::new("Kommit", (1110.0, 760.0), State::default, ui::view)
    };
    let app = App::new(spec)
        .color_scheme(ColorScheme::Dark)
        .keep_running();
    let handle = app.handle();
    let mut tray = None;
    let mut started = false;
    app.on_ready(move |_| {
        if started {
            return;
        }
        started = true;
        let tx = desktop::start(handle.clone());
        handle.update(move |s, _| s.tx = Some(tx));
        match create_tray(handle.clone()) {
            Ok(created) => {
                let available = created.host_shown().unwrap_or(false);
                tray = Some(created);
                handle.update(move |s, _| s.tray_available = available);
            }
            Err(error) => eprintln!("Kommit tray unavailable: {error}"),
        }
        // The callback owns the icon for as long as the app is running.
        let _ = &tray;
    })
    .on_close_request(|s, tx| {
        if s.tray_available && s.preferences.close_to_tray {
            CloseResponse::Close
        } else {
            tx.quit();
            CloseResponse::Defer
        }
    })
    .run();
}

fn keyboard_shortcut(s: &mut State, event: &rune::KeyEvent, tx: &mut rune::Tx) -> bool {
    if event.key == rune::Key::Escape && s.confirm_remove {
        s.confirm_remove = false;
        return true;
    }
    if !event.mods.primary() || event.mods.alt || event.mods.shift {
        return false;
    }
    match event.key {
        rune::Key::Command('n') => s.choose_folder(tx),
        rune::Key::Command(',') => s.open_settings(s.settings),
        rune::Key::Command('f') if s.current().is_some() => {
            s.page = Page::Activity;
            s.changes = None;
            tx.focus("activity-search", true);
        }
        _ => return false,
    }
    true
}

fn create_tray(handle: AppHandle<State>) -> Result<Tray, rune::TrayError> {
    let icon = TrayIcon::from_png(TRAY_ICON)?;
    let spec = TraySpec::new("com.ruvix.kommit", "Kommit", icon).menu(vec![
        TrayItem::action("open", "Show Kommit"),
        TrayItem::action("settings", "Settings"),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit Kommit"),
    ]);
    Tray::new(spec, move |event| match event {
        TrayEvent::Activate { token: Some(token) } => handle.activate(token),
        TrayEvent::Activate { token: None } => handle.open(),
        TrayEvent::Menu(id) if id == "open" => handle.open(),
        TrayEvent::Menu(id) if id == "settings" => {
            handle.update(|s, _| s.manage());
            handle.open();
        }
        TrayEvent::Menu(id) if id == "quit" => handle.quit(),
        TrayEvent::HostChanged(shown) => handle.update(move |s, _| s.tray_available = shown),
        _ => {}
    })
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use rune::{Env, Runtime};

    use super::*;
    use crate::desktop::{DiffScope, Edit, Request};
    use crate::state::Filter;

    fn runtime() -> (Runtime<State>, mpsc::Receiver<Request>) {
        runtime_at((1110.0, 760.0))
    }

    fn runtime_at(size: (f32, f32)) -> (Runtime<State>, mpsc::Receiver<Request>) {
        let (tx, rx) = mpsc::channel();
        let mut state = state::sample();
        state.tx = Some(tx);
        let mut rt = Runtime::new(state, ui::view, size, Env::new(true, 1.0));
        rt.on_key = Some(keyboard_shortcut);
        rt.frame(0.0);
        (rt, rx)
    }

    fn click(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt
            .find(key)
            .unwrap_or_else(|| panic!("Missing control {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.5);
    }

    #[test]
    fn bot_and_desktop_toggles_reach_their_settings_handlers() {
        let (mut rt, rx) = runtime();
        click(&mut rt, "nav-settings");
        click(&mut rt, "bot-push");
        assert!(matches!(rx.try_recv(), Ok(Request::Edit(id, Edit::Push)) if id == "kommit"));

        click(&mut rt, "appearance-settings");
        click(&mut rt, "color-Cyan");
        assert!(
            matches!(rx.try_recv(), Ok(Request::Edit(id, Edit::Color("#00E5FF"))) if id == "kommit")
        );
        click(&mut rt, "shape-ghost");
        assert!(
            matches!(rx.try_recv(), Ok(Request::Edit(id, Edit::Shape("ghost"))) if id == "kommit")
        );

        click(&mut rt, "desktop-settings");
        click(&mut rt, "pref-motion");
        assert!(rt.state.preferences.reduced_motion);
        assert!(
            matches!(rx.try_recv(), Ok(Request::SavePreferences(prefs)) if prefs.reduced_motion)
        );
    }

    #[test]
    fn bot_actions_are_direct_and_agent_settings_follow_the_selected_repository() {
        let (mut rt, rx) = runtime_at((760.0, 520.0));
        click(&mut rt, "activity-bot-settings");
        click(&mut rt, "run-bot");
        assert!(matches!(rx.try_recv(), Ok(Request::Run(id)) if id == "kommit"));

        click(&mut rt, "agents-settings");
        click(&mut rt, "bot-t3");
        assert!(matches!(rx.try_recv(), Ok(Request::Edit(id, Edit::T3Code)) if id == "kommit"));
        click(&mut rt, "repo-field-notes");
        assert!(rt.state.settings == SettingsPane::Agents);
        click(&mut rt, "bot-antigravity");
        assert!(
            matches!(rx.try_recv(), Ok(Request::Edit(id, Edit::Antigravity)) if id == "field-notes")
        );
    }

    #[test]
    fn repository_search_matches_paths_and_keeps_the_selected_bot() {
        let (mut rt, _) = runtime();
        assert!(rt.find("repository-search").is_none());
        rt.update(|state, _| {
            for index in 0..3 {
                let mut extra = state.bots[0].clone();
                extra.bot.id = format!("extra-{index}");
                extra.bot.repo = format!("D:/Archives/extra-{index}").into();
                state.bots.push(extra);
            }
        });
        rt.frame(0.5);
        click(&mut rt, "repository-search");
        rt.key(rune::KeyEvent {
            key: rune::Key::Text("PROJECTS/FIELD".into()),
            mods: rune::Mods::default(),
        });
        rt.frame(1.0);
        assert!(rt.find("repo-kommit").is_none());
        assert!(rt.find("repo-field-notes").is_some());
        assert_eq!(rt.state.selected.as_deref(), Some("kommit"));
    }

    #[test]
    fn keyboard_shortcuts_open_settings_focus_search_and_add_a_bot() {
        let (mut rt, _) = runtime();
        let command = |key| rune::KeyEvent {
            key: rune::Key::Command(key),
            mods: rune::Mods {
                cmd: true,
                ..Default::default()
            },
        };

        rt.key(command(','));
        rt.frame(0.5);
        assert!(rt.state.page == Page::Settings);
        rt.key(command('f'));
        rt.frame(1.0);
        assert!(rt.state.page == Page::Activity);
        assert_eq!(rt.presented_focus_key(), Some("activity-search"));
        rt.key(command('n'));
        rt.frame(1.5);
        assert!(matches!(
            rt.file_dialog(),
            Some((rune::FileDialogKind::Folder, _))
        ));
    }

    #[test]
    fn activity_filter_and_diff_scope_follow_the_selected_bot() {
        let (mut rt, rx) = runtime();
        click(&mut rt, "filter-issues");
        assert_eq!(rt.state.filter, Filter::Issues);
        assert!(rt.find("run-s2").is_some());
        assert!(rt.find("run-s4").is_none());

        click(&mut rt, "changes-tab");
        click(&mut rt, "diff-staged");
        assert!(
            matches!(rx.try_recv(), Ok(Request::Diff(id, DiffScope::Working)) if id == "kommit")
        );
        assert!(
            matches!(rx.try_recv(), Ok(Request::Diff(id, DiffScope::Staged)) if id == "kommit")
        );
        click(&mut rt, "repo-field-notes");
        assert!(
            matches!(rx.try_recv(), Ok(Request::Diff(id, DiffScope::Staged)) if id == "field-notes")
        );
    }

    #[test]
    fn new_bot_from_activity_opens_the_picker_and_goes_to_settings() {
        let (mut rt, rx) = runtime();
        click(&mut rt, "new-bot");
        assert!(matches!(
            rt.file_dialog(),
            Some((rune::FileDialogKind::Folder, _))
        ));
        let repo = std::path::PathBuf::from("D:/Projects/new-bot");
        rt.resolve_file_dialog(Some(repo.clone())).unwrap();
        rt.frame(1.0);
        assert!(rt.state.page == state::Page::Settings && rt.state.settings == SettingsPane::Bots);
        assert!(matches!(rx.try_recv(), Ok(Request::Add(path)) if path == repo));
    }
}
