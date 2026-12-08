use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Sender;

use kommit_core::events::EventKind;
use kommit_core::{Bot, Event, RunStatus, Trigger};
use rune::{FileDialogOptions, TextEdit, Tx};

use crate::desktop::{BotView, Changes, DiffScope, Edit, Preferences, Request, Setup};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Page {
    #[default]
    Activity,
    Settings,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SettingsPane {
    #[default]
    Bots,
    Agents,
    Appearance,
    Provider,
    Desktop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Filter {
    #[default]
    All,
    Commits,
    Issues,
}

pub(crate) struct State {
    pub page: Page,
    pub settings: SettingsPane,
    pub bots: Vec<BotView>,
    pub selected: Option<String>,
    pub pending_selection: Option<String>,
    pub setup: Setup,
    pub preferences: Preferences,
    pub tray_available: bool,
    pub loading: bool,
    pub notice: Option<(String, bool)>,
    pub name: TextEdit,
    pub seconds: TextEdit,
    pub repository_search: TextEdit,
    pub search: TextEdit,
    pub filter: Filter,
    pub expanded: Option<String>,
    pub confirm_remove: bool,
    pub changes: Option<DiffScope>,
    pub diff: Option<Result<Changes, String>>,
    pub tx: Option<Sender<Request>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            page: Page::Activity,
            settings: SettingsPane::Bots,
            bots: Vec::new(),
            selected: None,
            pending_selection: None,
            setup: Setup::default(),
            preferences: Preferences::default(),
            tray_available: false,
            loading: true,
            notice: None,
            name: TextEdit::default(),
            seconds: TextEdit::default(),
            repository_search: TextEdit::default(),
            search: TextEdit::default(),
            filter: Filter::All,
            expanded: None,
            confirm_remove: false,
            changes: None,
            diff: None,
            tx: None,
        }
    }
}

impl State {
    pub fn current(&self) -> Option<&BotView> {
        let id = self.selected.as_ref()?;
        self.bots.iter().find(|view| &view.bot.id == id)
    }

    pub fn replace_bots(&mut self, bots: Vec<BotView>) {
        let saved = self
            .current()
            .map(|view| (view.bot.name.clone(), view.bot.quiet_secs));
        self.bots = bots;
        self.loading = false;
        if let Some(id) = self.pending_selection.take() {
            self.select(Some(id));
        } else if self.current().is_none() {
            self.select(self.bots.first().map(|view| view.bot.id.clone()));
        } else if let (Some((name, seconds)), Some(view)) = (saved, self.current()) {
            let bot = view.bot.clone();
            if bot.name != name {
                self.name = TextEdit::new(bot.name);
            }
            if bot.quiet_secs != seconds {
                self.seconds = TextEdit::new(bot.quiet_secs.to_string());
            }
        }
    }

    pub fn select(&mut self, id: Option<String>) {
        if self.selected == id {
            return;
        }
        self.selected = id;
        let selected = self
            .current()
            .map(|view| (view.bot.name.clone(), view.bot.quiet_secs));
        self.name = TextEdit::new(selected.as_ref().map_or("", |(name, _)| name.as_str()));
        self.seconds =
            TextEdit::new(selected.map_or_else(String::new, |(_, secs)| secs.to_string()));
        self.expanded = None;
        self.confirm_remove = false;
        if let Some(scope) = self.changes {
            self.request_diff(scope);
        }
    }

    pub fn set_notice(&mut self, message: String, error: bool) -> bool {
        if self
            .notice
            .as_ref()
            .is_some_and(|notice| notice.0 == message && notice.1 == error)
        {
            return false;
        }
        self.notice = Some((message, error));
        true
    }

    pub fn send(&mut self, request: Request) {
        if let Some(tx) = &self.tx
            && tx.send(request).is_err()
        {
            self.set_notice(
                "The desktop service stopped. Restart Kommit to reconnect.".into(),
                true,
            );
        }
    }

    pub fn edit(&mut self, edit: Edit) {
        if let Some(id) = self.selected.clone() {
            self.send(Request::Edit(id, edit));
        }
    }

    pub fn save_name(&mut self) {
        self.edit(Edit::Name(self.name.text.clone()));
    }

    pub fn save_seconds(&mut self) {
        match self.seconds.text.trim().parse::<u64>() {
            Ok(seconds @ 5..=86_400) => self.edit(Edit::QuietSeconds(seconds)),
            _ => {
                self.set_notice(
                    "Enter a quiet period from 5 to 86,400 seconds.".into(),
                    true,
                );
            }
        }
    }

    pub fn update_preferences(&mut self, change: impl FnOnce(&mut Preferences)) {
        change(&mut self.preferences);
        self.send(Request::SavePreferences(self.preferences));
    }

    pub fn manage(&mut self) {
        self.open_settings(SettingsPane::Bots);
    }

    pub fn open_settings(&mut self, pane: SettingsPane) {
        self.page = Page::Settings;
        self.settings = pane;
        self.confirm_remove = false;
    }

    pub fn select_repository(&mut self, id: String) {
        self.select(Some(id));
        if self.page == Page::Settings
            && matches!(
                self.settings,
                SettingsPane::Provider | SettingsPane::Desktop
            )
        {
            self.manage();
        }
    }

    pub fn choose_folder(&mut self, tx: &mut Tx) {
        tx.open_folder(
            FileDialogOptions {
                title: "Choose a Git repository".into(),
                ..FileDialogOptions::new()
            },
            |state: &mut State, result, _| match result {
                Ok(Some(path)) => {
                    state.manage();
                    state.repository_search = TextEdit::default();
                    state.send(Request::Add(path));
                }
                Ok(None) => {}
                Err(error) => {
                    state.set_notice(format!("Could not choose a folder. {error}"), true);
                }
            },
        );
    }

    pub fn request_diff(&mut self, scope: DiffScope) {
        self.changes = Some(scope);
        self.diff = None;
        if let Some(id) = self.selected.clone() {
            self.send(Request::Diff(id, scope));
        }
    }

    pub fn show_changes(&mut self, id: String, scope: DiffScope, result: Result<Changes, String>) {
        if self.selected.as_ref() == Some(&id) && self.changes == Some(scope) {
            self.diff = Some(result);
        }
    }
}

pub(crate) struct Run<'a> {
    pub id: &'a str,
    pub events: Vec<&'a Event>,
    pub trigger: Trigger,
    pub status: Option<RunStatus>,
    pub commits: usize,
    pub skipped: bool,
}

impl Run<'_> {
    pub fn matches(&self, filter: Filter, query: &str) -> bool {
        let matches_filter = match filter {
            Filter::All => true,
            Filter::Commits => self.commits > 0,
            Filter::Issues => {
                self.status == Some(RunStatus::Failed)
                    || self
                        .events
                        .iter()
                        .any(|event| matches!(event.kind, EventKind::ToolFailed { .. }))
            }
        };
        matches_filter
            && (query.is_empty()
                || trigger_name(self.trigger).to_lowercase().contains(query)
                || self.events.iter().any(|event| match &event.kind {
                    EventKind::Commit { sha, subject } => [sha, subject]
                        .iter()
                        .any(|value| value.to_lowercase().contains(query)),
                    EventKind::RunStarted {
                        request,
                        agent_message,
                        branch,
                        ..
                    } => [request, agent_message, branch]
                        .into_iter()
                        .flatten()
                        .any(|value| value.to_lowercase().contains(query)),
                    EventKind::RunFinished {
                        error: Some(text), ..
                    } => text.to_lowercase().contains(query),
                    EventKind::ToolFailed { name, error } => [name, error]
                        .iter()
                        .any(|value| value.to_lowercase().contains(query)),
                    EventKind::Report { text } => text.to_lowercase().contains(query),
                    EventKind::Push { detail: text, .. }
                    | EventKind::Skipped { reason: text, .. } => {
                        text.to_lowercase().contains(query)
                    }
                    _ => false,
                }))
    }
}

pub(crate) fn runs(events: &[Event]) -> Vec<Run<'_>> {
    let mut runs = Vec::<Run<'_>>::new();
    let mut indices = HashMap::new();
    for event in events {
        let id = event.run.as_str();
        let index = *indices.entry(id).or_insert_with(|| {
            runs.push(Run {
                id,
                events: Vec::new(),
                trigger: Trigger::Manual,
                status: None,
                commits: 0,
                skipped: false,
            });
            runs.len() - 1
        });
        let run = &mut runs[index];
        match event.kind {
            EventKind::RunStarted { trigger, .. } => run.trigger = trigger,
            EventKind::Skipped { trigger, .. } => {
                run.trigger = trigger;
                run.skipped = true;
            }
            EventKind::RunFinished { status, .. } => run.status = Some(status),
            EventKind::Commit { .. } => run.commits += 1,
            _ => {}
        }
        run.events.push(event);
    }
    runs.reverse();
    runs
}

pub(crate) fn trigger_name(trigger: Trigger) -> &'static str {
    trigger.label()
}

pub(crate) fn sample() -> State {
    let mk = |id: &str, name: &str, index: usize, paused| BotView {
        bot: Bot {
            id: id.into(),
            name: name.into(),
            repo: PathBuf::from(format!("D:/Projects/{id}")),
            push: index == 0,
            triggers: Default::default(),
            quiet_secs: 120,
            paused,
            changelog: index == 0,
            created_ms: 0,
            avatar: Some(crate::avatar::new_look(index)),
        },
        events: Vec::new(),
        running: false,
        claude_hook: true,
    };
    let mut primary = mk("kommit", "Kommit", 0, false);
    primary.bot.triggers.quiet = true;
    let start = |trigger| EventKind::RunStarted {
        trigger,
        branch: Some("main".into()),
        request: None,
        agent_message: None,
    };
    let finish = |status, commits, error| EventKind::RunFinished {
        status,
        commits,
        error,
    };
    let commit = |sha: &str, subject: &str| EventKind::Commit {
        sha: sha.into(),
        subject: subject.into(),
    };
    let mut add = |id: &str, time: &str, kinds: Vec<EventKind>| {
        primary.events.extend(kinds.into_iter().map(|kind| Event {
            at: time.into(),
            ms: 0,
            run: id.into(),
            kind,
        }));
    };
    add(
        "s1",
        "2026-12-07T09:20:00Z",
        vec![start(Trigger::Manual), finish(RunStatus::Nothing, 0, None)],
    );
    add(
        "s2",
        "2026-12-07T10:15:00Z",
        vec![
            start(Trigger::Quiet),
            finish(
                RunStatus::Failed,
                0,
                Some("The model provider is temporarily unavailable.".into()),
            ),
        ],
    );
    add(
        "s3",
        "2026-12-07T11:42:00Z",
        vec![
            start(Trigger::Claude),
            commit("4c78a19", "Refine the repository picker"),
            finish(RunStatus::Committed, 1, None),
        ],
    );
    add(
        "s4",
        "2026-12-07T12:48:00Z",
        vec![
            start(Trigger::Codex),
            commit("a81cb39", "Keep activity filters across bot switches"),
            commit("c0fa215", "Clarify empty repository states"),
            EventKind::Push {
                ok: true,
                detail: "main → origin/main".into(),
            },
            finish(RunStatus::Committed, 2, None),
        ],
    );
    let mut state = State {
        loading: false,
        tray_available: true,
        ..State::default()
    };
    state.replace_bots(vec![
        primary,
        mk("field-notes", "Field Notes", 1, false),
        mk("relay-api", "Relay API", 2, true),
    ]);
    state.setup = Setup {
        model: "coding-model".into(),
        endpoint: "https://api.openai.com/v1/chat/completions".into(),
        key_status: "set in config.toml".into(),
        config_path: PathBuf::from("C:/Users/you/.kommit/config.toml"),
        cli: Some(PathBuf::from("C:/Users/you/.cargo/bin/kommit.exe")),
        codex_hook: true,
        t3_cli: true,
        grok_hook: false,
        antigravity_hook: false,
        problem: None,
    };
    state
}
