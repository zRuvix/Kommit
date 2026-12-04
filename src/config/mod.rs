use std::env;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, de::IgnoredAny};

const TEMPLATE: &str = include_str!("../../config.example.toml");
const MAX_CONFIG_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ChatContext {
    Off,
    #[default]
    Status,
    Staged,
    Working,
    Repo,
}

impl ChatContext {
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Status => "status",
            Self::Staged => "staged",
            Self::Working => "working",
            Self::Repo => "repo",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "off" => Ok(Self::Off),
            "status" => Ok(Self::Status),
            "staged" => Ok(Self::Staged),
            "working" => Ok(Self::Working),
            "repo" => Ok(Self::Repo),
            _ => bail!("Set the context to off, status, staged, working, or repo."),
        }
    }
}

/// How much Kommit may change the repository without asking first.
#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Approval {
    /// Inspect only. Kommit suggests commands instead of running them.
    ReadOnly,
    /// Ask before every change to the repository.
    Ask,
    /// Run local changes (stage, commit, branch, stash) directly; ask before pushing or pulling.
    #[default]
    Auto,
}

impl Approval {
    pub fn name(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::Ask => "ask",
            Self::Auto => "auto",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "read-only" | "readonly" | "off" => Ok(Self::ReadOnly),
            "ask" => Ok(Self::Ask),
            "auto" => Ok(Self::Auto),
            _ => bail!("Set approval to read-only, ask, or auto."),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub model: Option<String>,
    pub base_url: Option<String>,
    #[serde(alias = "KOMMIT_API_KEY")]
    pub api_key: Option<String>,
    pub context: ChatContext,
    pub approval: Approval,
    // Accept configs from versions that exposed a custom system prompt.
    #[serde(rename = "system_prompt")]
    _legacy_system_prompt: Option<IgnoredAny>,
}

pub struct ConfigFile {
    path: PathBuf,
    explicit: bool,
}

impl ConfigFile {
    pub fn new(path: Option<PathBuf>) -> Result<Self> {
        match path {
            Some(path) => Ok(Self {
                path: std::path::absolute(path)?,
                explicit: true,
            }),
            None => Ok(Self {
                path: env::home_dir()
                    .context("Could not find your home directory. Pass --config <FILE>.")?
                    .join(".kommit")
                    .join("config.toml"),
                explicit: false,
            }),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<Settings> {
        let mut settings = self.read_settings()?;
        settings.model = env_value("KOMMIT_MODEL").or(settings.model);
        settings.base_url = env_value("KOMMIT_BASE_URL").or(settings.base_url);
        if let Some(value) = env_value("KOMMIT_CONTEXT") {
            settings.context = ChatContext::parse(&value).context("Invalid KOMMIT_CONTEXT")?;
        }
        if let Some(value) = env_value("KOMMIT_APPROVAL") {
            settings.approval = Approval::parse(&value).context("Invalid KOMMIT_APPROVAL")?;
        }
        Ok(settings)
    }

    pub fn init(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Could not create {}", parent.display()))?;
        }
        let file = File::options()
            .write(true)
            .create_new(true)
            .open(&self.path);
        let mut file = match file {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                bail!("Config already exists at {}.", self.path.display());
            }
            result => {
                result.with_context(|| format!("Could not create {}", self.path.display()))?
            }
        };
        file.write_all(TEMPLATE.as_bytes())
            .with_context(|| format!("Could not write {}", self.path.display()))
    }

    fn read_settings(&self) -> Result<Settings> {
        let file = match File::open(&self.path) {
            Err(error) if error.kind() == ErrorKind::NotFound && !self.explicit => {
                return Ok(Settings::default());
            }
            result => result.with_context(|| format!("Could not open {}", self.path.display()))?,
        };
        let mut bytes = Vec::new();
        file.take(MAX_CONFIG_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .with_context(|| format!("Could not read {}", self.path.display()))?;
        ensure!(
            bytes.len() <= MAX_CONFIG_BYTES,
            "Config file {} exceeds 64 KiB.",
            self.path.display()
        );
        let source = std::str::from_utf8(&bytes)
            .with_context(|| format!("Config file {} must be UTF-8", self.path.display()))?;
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        toml::from_str(source).map_err(|error| {
            let location = error.span().map_or(String::new(), |span| {
                let line = source.as_bytes()[..span.start.min(source.len())]
                    .iter()
                    .filter(|&&byte| byte == b'\n')
                    .count() + 1;
                format!(" at line {line}")
            });
            anyhow!(
                "Invalid configuration in {}{location}. Expected model, base_url, and api_key strings, a context of off, status, staged, working, or repo, and an approval of read-only, ask, or auto.",
                self.path.display()
            )
        })
    }
}

pub fn env_value(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}
