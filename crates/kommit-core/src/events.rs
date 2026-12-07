//! Each bot's activity, as JSON Lines in `~/.kommit/bots/<id>/events.jsonl`.
//!
//! Runs append one event per line while they work, so the app can show them
//! live by reading new lines. A line is one complete JSON object.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Rotate to `events.old.jsonl` past this size.
const LOG_LIMIT: u64 = 4 * 1024 * 1024;

/// What started a run.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Trigger {
    Claude,
    Codex,
    #[serde(rename = "t3-code")]
    T3Code,
    #[serde(rename = "grok-build")]
    GrokBuild,
    Antigravity,
    Quiet,
    Manual,
}

impl Trigger {
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::T3Code => "t3-code",
            Self::GrokBuild => "grok-build",
            Self::Antigravity => "antigravity",
            Self::Quiet => "quiet",
            Self::Manual => "manual",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::T3Code => "T3 Code",
            Self::GrokBuild => "Grok Build",
            Self::Antigravity => "Antigravity",
            Self::Quiet => "Quiet files",
            Self::Manual => "Manual run",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "claude" => Ok(Self::Claude),
            "codex" => Ok(Self::Codex),
            "t3" | "t3-code" => Ok(Self::T3Code),
            "grok" | "grok-build" => Ok(Self::GrokBuild),
            "antigravity" => Ok(Self::Antigravity),
            "quiet" => Ok(Self::Quiet),
            "manual" => Ok(Self::Manual),
            _ => anyhow::bail!(
                "Unknown trigger {value}. Use claude, codex, t3-code, grok-build, antigravity, quiet, or manual."
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RunStatus {
    /// At least one commit was made (and pushed, when push is on).
    Committed,
    /// The bot looked and found nothing worth committing.
    Nothing,
    /// Something went wrong; `error` says what.
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Event {
    /// RFC 3339 UTC time.
    pub at: String,
    /// Milliseconds since the Unix epoch, for sorting.
    pub ms: u64,
    /// Groups the events of one run.
    pub run: String,
    #[serde(flatten)]
    pub kind: EventKind,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventKind {
    RunStarted {
        trigger: Trigger,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
        /// The user's last request in the coding session.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
        /// The coding agent's final answer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_message: Option<String>,
    },
    /// A Git step the bot took.
    Tool {
        name: String,
        summary: String,
    },
    ToolFailed {
        name: String,
        error: String,
    },
    Commit {
        sha: String,
        subject: String,
    },
    Push {
        ok: bool,
        detail: String,
    },
    /// The bot's own summary of the run.
    Report {
        text: String,
    },
    /// A trigger arrived but the bot did not run.
    Skipped {
        trigger: Trigger,
        reason: String,
    },
    RunFinished {
        status: RunStatus,
        commits: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
}

/// Appends one event as a single line.
pub fn append(path: &Path, event: &Event) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::metadata(path).is_ok_and(|meta| meta.len() > LOG_LIMIT) {
        let _ = fs::rename(path, path.with_extension("old.jsonl"));
    }
    let mut line = serde_json::to_string(event)?;
    line.push('\n');
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("Could not open {}", path.display()))?;
    // One write per line keeps concurrent writers from interleaving inside a line.
    file.write_all(line.as_bytes())?;
    Ok(())
}

/// The newest `limit` events, oldest first. Unreadable lines are skipped.
pub fn read_recent(path: &Path, limit: usize) -> Result<Vec<Event>> {
    let (events, _) = read_from(path, 0)?;
    let skip = events.len().saturating_sub(limit);
    Ok(events.into_iter().skip(skip).collect())
}

/// Events after byte `offset`, and the offset to continue from. Used to follow
/// a log as it grows. A partly written last line is left for the next call.
pub fn read_from(path: &Path, offset: u64) -> Result<(Vec<Event>, u64)> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), 0)),
        Err(error) => {
            return Err(error).with_context(|| format!("Could not read {}", path.display()));
        }
    };
    let length = file.metadata()?.len();
    // The log was rotated or truncated: start over.
    let offset = if offset > length { 0 } else { offset };
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let complete = bytes
        .iter()
        .rposition(|&byte| byte == b'\n')
        .map_or(0, |end| end + 1);
    let events = String::from_utf8_lossy(&bytes[..complete])
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    Ok((events, offset + complete as u64))
}

#[cfg(test)]
mod tests {
    use super::{Event, EventKind, RunStatus, Trigger, append, read_from, read_recent};
    use crate::testing::TempDir;

    fn event(run: &str, kind: EventKind) -> Event {
        Event {
            at: "2026-12-04T06:06:38Z".into(),
            ms: 1,
            run: run.into(),
            kind,
        }
    }

    #[test]
    fn appends_and_reads_back_events() {
        let dir = TempDir::new();
        let path = dir.path().join("bot/events.jsonl");
        let started = event(
            "r1",
            EventKind::RunStarted {
                trigger: Trigger::Codex,
                branch: Some("main".into()),
                request: None,
                agent_message: Some("Done.".into()),
            },
        );
        append(&path, &started).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(r#""type":"run_started""#) && text.contains(r#""trigger":"codex""#));
        assert!(!text.contains("request"));

        let (events, offset) = read_from(&path, 0).unwrap();
        assert_eq!(events, [started]);
        let finished = event(
            "r1",
            EventKind::RunFinished {
                status: RunStatus::Committed,
                commits: 2,
                error: None,
            },
        );
        append(&path, &finished).unwrap();
        // A half-written line waits for the next read.
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .and_then(|mut file| std::io::Write::write_all(&mut file, b"{\"at\":"))
            .unwrap();
        let (events, next) = read_from(&path, offset).unwrap();
        assert_eq!(events, std::slice::from_ref(&finished));
        assert_eq!(read_from(&path, next).unwrap().0, []);
        assert_eq!(read_recent(&path, 1).unwrap(), [finished]);
        assert_eq!(read_from(&dir.path().join("none"), 0).unwrap().0, []);
    }
}
