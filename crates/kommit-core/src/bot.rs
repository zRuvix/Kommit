//! Bots and where Kommit keeps them.
//!
//! `~/.kommit/` holds `config.toml` (the model provider), `bots.json` (the bot
//! list), and `bots/<id>/` with each bot's event log and run state.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::events::Trigger;
use crate::git::Repository;
use crate::time::now_ms;

/// Kommit's data folder.
#[derive(Clone, Debug)]
pub struct Home {
    root: PathBuf,
}

impl Home {
    /// `KOMMIT_HOME` if set, otherwise `~/.kommit`.
    pub fn locate() -> Result<Self> {
        if let Some(root) = crate::config::env_value("KOMMIT_HOME") {
            return Ok(Self::at(root));
        }
        let home = std::env::home_dir().context("Could not find your home directory.")?;
        Ok(Self::at(home.join(".kommit")))
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn config_path(&self) -> PathBuf {
        self.root.join("config.toml")
    }

    pub fn registry_path(&self) -> PathBuf {
        self.root.join("bots.json")
    }

    /// The folder holding one bot's event log and run state.
    pub fn bot_dir(&self, id: &str) -> PathBuf {
        self.root.join("bots").join(id)
    }

    pub fn events_path(&self, id: &str) -> PathBuf {
        self.bot_dir(id).join("events.jsonl")
    }
}

/// One bot: it watches one repository.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Bot {
    /// Stable, filesystem-safe identifier, also the name of its data folder.
    pub id: String,
    pub name: String,
    /// The repository's top-level folder, as Git reports it.
    pub repo: PathBuf,
    /// Push the current branch after committing.
    #[serde(default)]
    pub push: bool,
    #[serde(default)]
    pub triggers: Triggers,
    /// Seconds without edits before a quiet-trigger commit.
    #[serde(default = "default_quiet")]
    pub quiet_secs: u64,
    /// A paused bot ignores every trigger.
    #[serde(default)]
    pub paused: bool,
    /// Add a CHANGELOG.md entry with each user-facing commit.
    #[serde(default)]
    pub changelog: bool,
    #[serde(default)]
    pub created_ms: u64,
    /// How the bot looks in the app. Older bot lists get one picked from the id.
    #[serde(default)]
    pub avatar: Option<Avatar>,
}

/// A blob-avatar body: one of its shape names and a six-digit hex color.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Avatar {
    pub shape: String,
    pub color: String,
}

const SHAPES: [&str; 12] = [
    "circle", "pebble", "squircle", "ghost", "cat", "bear", "bunny", "cloud", "droplet", "flower",
    "clover", "amoeba",
];
const COLORS: [&str; 10] = [
    "#7FD8BE", "#A9A1F5", "#F7A88B", "#F5C451", "#8EC5FF", "#F49AC1", "#B8E07A", "#FFB86B",
    "#9AD7E8", "#D4B3FF",
];

impl Avatar {
    /// A stable pick for a bot id, so a bot keeps its look until you change it.
    pub fn for_id(id: &str) -> Self {
        // FNV-1a: stable across runs and platforms.
        let hash = id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
        Self {
            shape: SHAPES[(hash % SHAPES.len() as u64) as usize].into(),
            color: COLORS[((hash >> 16) % COLORS.len() as u64) as usize].into(),
        }
    }
}

impl Bot {
    pub fn avatar(&self) -> Avatar {
        self.avatar
            .clone()
            .unwrap_or_else(|| Avatar::for_id(&self.id))
    }
}

/// What wakes a bot up.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Triggers {
    /// A Claude Code response finished in the repository.
    #[serde(default = "yes")]
    pub claude: bool,
    /// A Codex response finished in the repository.
    #[serde(default = "yes")]
    pub codex: bool,
    #[serde(default)]
    pub t3: bool,
    #[serde(default)]
    pub grok: bool,
    #[serde(default)]
    pub antigravity: bool,
    /// Files stopped changing for `quiet_secs` (needs the app or `kommit watch` running).
    #[serde(default)]
    pub quiet: bool,
}

impl Default for Triggers {
    fn default() -> Self {
        Self {
            claude: true,
            codex: true,
            t3: false,
            grok: false,
            antigravity: false,
            quiet: false,
        }
    }
}

impl Triggers {
    pub fn listens_to(self, trigger: Trigger) -> bool {
        match trigger {
            Trigger::Claude => self.claude,
            Trigger::Codex => self.codex,
            Trigger::T3Code => self.t3,
            Trigger::GrokBuild => self.grok,
            Trigger::Antigravity => self.antigravity,
            Trigger::Quiet => self.quiet,
            Trigger::Manual => true,
        }
    }
}

fn yes() -> bool {
    true
}

fn default_quiet() -> u64 {
    120
}

#[derive(Serialize, Deserialize)]
struct RegistryFile {
    version: u32,
    bots: Vec<Bot>,
}

/// The list of bots in `bots.json`.
pub struct Registry {
    path: PathBuf,
    pub bots: Vec<Bot>,
}

impl Registry {
    pub fn load(home: &Home) -> Result<Self> {
        let path = home.registry_path();
        let bots = match fs::read_to_string(&path) {
            Ok(text) if text.trim().is_empty() => Vec::new(),
            Ok(text) => {
                let file: RegistryFile = serde_json::from_str(text.trim_start_matches('\u{feff}'))
                    .with_context(|| format!("{} is not a valid bot list.", path.display()))?;
                file.bots
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                return Err(error).with_context(|| format!("Could not read {}", path.display()));
            }
        };
        Ok(Self { path, bots })
    }

    pub fn save(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Could not create {}", parent.display()))?;
        }
        let file = RegistryFile {
            version: 1,
            bots: self.bots.clone(),
        };
        // Write beside the file and rename, so a crash cannot leave half a bot list.
        let temporary = self.path.with_extension("json.tmp");
        fs::write(&temporary, serde_json::to_string_pretty(&file)? + "\n")?;
        fs::rename(&temporary, &self.path)
            .with_context(|| format!("Could not write {}", self.path.display()))
    }

    /// Registers a bot for the repository containing `dir`.
    pub fn add(&mut self, dir: &Path, name: Option<&str>) -> Result<Bot> {
        let repo = Repository::discover(dir)
            .with_context(|| format!("{} is not inside a Git repository.", dir.display()))?;
        let root = repo.root().to_path_buf();
        if let Some(existing) = self.for_repo(&root) {
            bail!("{} already has a bot: {}.", root.display(), existing.name);
        }
        let name = match name.map(str::trim).filter(|name| !name.is_empty()) {
            Some(name) => name.to_owned(),
            None => root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "bot".into()),
        };
        ensure!(
            name.chars().count() <= 60,
            "Keep the bot name under 60 characters."
        );
        let bot = Bot {
            id: self.unique_id(&name),
            name,
            repo: root,
            push: false,
            triggers: Triggers::default(),
            quiet_secs: default_quiet(),
            paused: false,
            changelog: false,
            created_ms: now_ms(),
            avatar: None,
        };
        let bot = Bot {
            avatar: Some(Avatar::for_id(&bot.id)),
            ..bot
        };
        self.bots.push(bot.clone());
        Ok(bot)
    }

    /// Removes a bot by id or name and returns it.
    pub fn remove(&mut self, key: &str) -> Result<Bot> {
        let index = self.index(key)?;
        Ok(self.bots.remove(index))
    }

    /// A bot by id, or by name when no id matches.
    pub fn find(&self, key: &str) -> Result<&Bot> {
        Ok(&self.bots[self.index(key)?])
    }

    pub fn find_mut(&mut self, key: &str) -> Result<&mut Bot> {
        let index = self.index(key)?;
        Ok(&mut self.bots[index])
    }

    /// The bot watching the repository at `root`.
    pub fn for_repo(&self, root: &Path) -> Option<&Bot> {
        let wanted = path_key(root);
        self.bots.iter().find(|bot| path_key(&bot.repo) == wanted)
    }

    fn index(&self, key: &str) -> Result<usize> {
        let key = key.trim();
        self.bots
            .iter()
            .position(|bot| bot.id == key)
            .or_else(|| {
                self.bots
                    .iter()
                    .position(|bot| bot.name.eq_ignore_ascii_case(key))
            })
            .with_context(|| format!("No bot named {key}. Run kommit bot list to see them."))
    }

    fn unique_id(&self, name: &str) -> String {
        let mut base: String = name
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() {
                    ch.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        base = base
            .split('-')
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        base.truncate(40);
        if base.is_empty() {
            base = "bot".into();
        }
        let mut id = base.clone();
        let mut number = 2;
        while self.bots.iter().any(|bot| bot.id == id) {
            id = format!("{base}-{number}");
            number += 1;
        }
        id
    }
}

/// A comparable form of a path: forward slashes, no trailing slash, and
/// case-insensitive on Windows.
fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.trim_end_matches('/');
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::{Home, Registry};
    use crate::testing::{TempDir, TempRepo};

    #[test]
    fn adds_finds_saves_and_removes_bots() {
        let home_dir = TempDir::new();
        let home = Home::at(home_dir.path());
        let repo = TempRepo::new();
        std::fs::create_dir_all(repo.path.join("src")).unwrap();

        let mut registry = Registry::load(&home).unwrap();
        let bot = registry
            .add(&repo.path.join("src"), Some("My App!"))
            .unwrap();
        assert_eq!(bot.id, "my-app");
        assert!(bot.triggers.claude && bot.triggers.codex && !bot.push);
        assert!(registry.add(&repo.path, None).is_err(), "one bot per repo");
        registry.save().unwrap();

        let mut registry = Registry::load(&home).unwrap();
        assert_eq!(registry.bots.len(), 1);
        let root = crate::git::Repository::discover(&repo.path).unwrap();
        assert_eq!(registry.for_repo(root.root()).unwrap().id, "my-app");
        assert_eq!(registry.find("MY APP!").unwrap().id, "my-app");
        assert!(registry.find("missing").is_err());
        assert_eq!(registry.unique_id("My App"), "my-app-2");

        registry.remove("my-app").unwrap();
        assert!(registry.bots.is_empty());
    }
}
