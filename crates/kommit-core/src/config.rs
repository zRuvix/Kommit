//! The model provider settings in `~/.kommit/config.toml`.

use std::env;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, de::IgnoredAny};

use crate::bot::Home;

const TEMPLATE: &str = include_str!("../../../config.example.toml");
const MAX_CONFIG_BYTES: usize = 64 * 1024;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub model: Option<String>,
    pub base_url: Option<String>,
    #[serde(alias = "KOMMIT_API_KEY")]
    pub api_key: Option<String>,
    // Accepted and ignored: settings from the terminal chat that bots do not use.
    #[serde(rename = "context")]
    _legacy_context: Option<IgnoredAny>,
    #[serde(rename = "approval")]
    _legacy_approval: Option<IgnoredAny>,
    #[serde(rename = "system_prompt")]
    _legacy_system_prompt: Option<IgnoredAny>,
}

#[derive(Clone, Debug)]
pub struct ConfigFile {
    path: PathBuf,
    explicit: bool,
}

impl ConfigFile {
    /// `path` overrides the default `config.toml` in Kommit's home folder.
    pub fn new(path: Option<PathBuf>, home: &Home) -> Result<Self> {
        Ok(match path {
            Some(path) => Self {
                path: std::path::absolute(path)?,
                explicit: true,
            },
            None => Self {
                path: home.config_path(),
                explicit: false,
            },
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether the file was chosen with `--config` rather than by default.
    pub fn explicit(&self) -> bool {
        self.explicit
    }

    pub fn load(&self) -> Result<Settings> {
        let mut settings = self.read_settings()?;
        settings.model = env_value("KOMMIT_MODEL").or(settings.model);
        settings.base_url = env_value("KOMMIT_BASE_URL").or(settings.base_url);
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
                    .count()
                    + 1;
                format!(" at line {line}")
            });
            anyhow!(
                "Invalid configuration in {}{location}. Expected model, base_url, and api_key strings.",
                self.path.display()
            )
        })
    }
}

/// The provider settings a run would use, checked without calling the provider.
pub struct ModelCheck {
    pub model: String,
    pub endpoint: String,
    pub api_key: &'static str,
}

impl ConfigFile {
    pub fn check(&self) -> Result<ModelCheck> {
        let model = crate::model::Model::from_settings(self.load()?)?;
        Ok(ModelCheck {
            endpoint: model.endpoint().to_string(),
            api_key: model.api_key_status(),
            model: model.name,
        })
    }
}

pub fn env_value(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::ConfigFile;
    use crate::bot::Home;
    use crate::testing::TempDir;

    #[test]
    fn reads_old_chat_configs_and_creates_the_template() {
        let dir = TempDir::new();
        let home = Home::at(dir.path());
        let config = ConfigFile::new(None, &home).unwrap();
        assert!(
            config.load().unwrap().model.is_none(),
            "missing file is fine"
        );
        config.init().unwrap();
        assert!(config.init().is_err());
        std::fs::write(
            config.path(),
            "model = \"m\"\ncontext = \"status\"\napproval = \"auto\"\n",
        )
        .unwrap();
        assert_eq!(config.load().unwrap().model.as_deref(), Some("m"));
        std::fs::write(config.path(), "colour = 1\n").unwrap();
        assert!(config.load().err().unwrap().to_string().contains("line 1"));
    }
}
