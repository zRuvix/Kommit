//! Watches the T3 Code host CLI's JSON thread feed for new completed turns.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::bot::{Bot, Home, Registry};
use crate::events::Trigger;
use crate::git::{Repository, command::hide_window};
use crate::run::{self, Session};

pub const INTERVAL: Duration = Duration::from_secs(12);
const OUTPUT_LIMIT: usize = 16 * 1024 * 1024;

pub fn cli_path() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["t3.exe", "t3.cmd"]
    } else {
        &["t3"]
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::home_dir();
    std::env::split_paths(&path)
        .chain(home.as_ref().map(|home| home.join(".t3/bin")))
        .chain(home.as_ref().map(|home| home.join(".local/bin")))
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|path| path.is_file())
}

#[derive(Default)]
pub struct Watcher {
    repos: HashMap<String, Observed>,
}

impl Watcher {
    /// Existing completions are a baseline. A turn still running on the first
    /// poll can trigger once it and its background work have finished.
    pub fn poll(&mut self, home: &Home, mut start: impl FnMut(&Bot) -> Result<()>) -> Result<()> {
        let registry = Registry::load(home)?;
        let bots = registry
            .bots
            .iter()
            .filter(|bot| bot.triggers.t3 && !bot.paused);
        self.repos
            .retain(|id, _| bots.clone().any(|bot| &bot.id == id));
        if bots.clone().next().is_none() {
            return Ok(());
        }
        let cli = cli_path().context("Install the T3 Code host CLI to watch T3 Code turns.")?;
        let mut first_error = None;
        for bot in bots {
            match self
                .repos
                .entry(bot.id.clone())
                .or_default()
                .poll(&cli, home, bot, &mut start)
            {
                Err(error) if first_error.is_none() => {
                    first_error = Some(error.context(format!("T3 Code for {}", bot.name)));
                }
                _ => {}
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}

#[derive(Default)]
struct Observed {
    initialized: bool,
    completed: HashMap<String, String>,
}

impl Observed {
    fn poll(
        &mut self,
        cli: &Path,
        home: &Home,
        bot: &Bot,
        start: &mut impl FnMut(&Bot) -> Result<()>,
    ) -> Result<()> {
        let args = ["thread", "list", "--json", "--project"];
        let threads: Vec<Thread> = query(cli, &bot.repo, &args, Some(&bot.repo))?;
        self.update(threads, |thread_id, run_id| {
            let args = [
                "thread",
                "show",
                "--json",
                "--messages",
                "12",
                "--",
                thread_id,
            ];
            let detail: Detail = query(cli, &bot.repo, &args, None)?;
            if detail.thread.completed_run() != Some(run_id)
                || detail.thread.pending_request_count != 0
            {
                return Ok(false);
            }
            if let Some(repo) = detail.repository(&bot.repo)? {
                let session = detail.session(run_id);
                run::handle_completion(home, Trigger::T3Code, repo, &session, &mut *start)?;
            }
            Ok(true)
        })
    }

    fn update(
        &mut self,
        threads: Vec<Thread>,
        mut deliver: impl FnMut(&str, &str) -> Result<bool>,
    ) -> Result<()> {
        if !self.initialized {
            self.completed
                .extend(threads.into_iter().filter_map(|thread| {
                    let run = thread.completed_run()?.to_owned();
                    Some((thread.thread_id, run))
                }));
            self.initialized = true;
            return Ok(());
        }
        self.completed
            .retain(|id, _| threads.iter().any(|thread| &thread.thread_id == id));
        let mut error = None;
        for thread in threads {
            let Some(run_id) = thread.completed_run() else {
                continue;
            };
            if self
                .completed
                .get(&thread.thread_id)
                .is_some_and(|previous| previous == run_id)
            {
                continue;
            }
            match deliver(&thread.thread_id, run_id) {
                Ok(true) => {
                    self.completed
                        .insert(thread.thread_id.clone(), run_id.to_owned());
                }
                Err(failure) if error.is_none() => error = Some(failure),
                _ => {}
            }
        }
        error.map_or(Ok(()), Err)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thread {
    thread_id: String,
    latest_run_id: Option<String>,
    status: String,
    parent_thread_id: Option<String>,
    worktree_path: Option<PathBuf>,
    #[serde(default)]
    pending_background_tasks: Vec<Value>,
    #[serde(default)]
    blocked_on_thread_wait: bool,
    #[serde(default)]
    pending_request_count: u32,
}

impl Thread {
    fn completed_run(&self) -> Option<&str> {
        if self.status == "completed"
            && self.parent_thread_id.is_none()
            && self.pending_background_tasks.is_empty()
            && !self.blocked_on_thread_wait
        {
            self.latest_run_id.as_deref()
        } else {
            None
        }
    }
}

#[derive(Deserialize)]
struct Detail {
    thread: Thread,
    messages: Vec<Message>,
}

impl Detail {
    fn repository<'a>(&'a self, expected: &'a Path) -> Result<Option<&'a Path>> {
        if let Some(root) = self.thread.worktree_path.as_deref() {
            let matches = root.is_absolute()
                && root.canonicalize().is_ok_and(|root| {
                    expected
                        .canonicalize()
                        .is_ok_and(|expected| expected == root)
                });
            return Ok(matches.then_some(root));
        }
        // A T3 project query made from a linked worktree may resolve its parent
        // project. A thread without an explicit worktree belongs to that project.
        let repo = Repository::discover(expected)?;
        Ok((repo.git_dir()? == repo.common_dir()?).then_some(expected))
    }

    fn session(&self, run_id: &str) -> Session {
        let last = |role| {
            self.messages
                .iter()
                .rev()
                .find(|message| message.run_id.as_deref() == Some(run_id) && message.role == role)
                .map(|message| message.text.as_str())
        };
        Session::from_messages(last("user"), last("assistant"))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    role: String,
    run_id: Option<String>,
    text: String,
}

fn query<T: DeserializeOwned>(
    cli: &Path,
    repo: &Path,
    args: &[&str],
    path_arg: Option<&Path>,
) -> Result<T> {
    let mut command = Command::new(cli);
    command
        .current_dir(repo)
        .args(args)
        .args(path_arg)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    hide_window(&mut command);
    let output = command
        .output()
        .context("Could not start the T3 Code CLI.")?;
    ensure!(
        output.status.success(),
        "T3 Code could not read this project or thread. Check that its host is running and the repository is registered."
    );
    ensure!(
        output.stdout.len() <= OUTPUT_LIMIT,
        "The T3 Code response was too large."
    );
    serde_json::from_slice(&output.stdout).context("T3 Code returned unexpected thread JSON.")
}

#[cfg(test)]
mod tests {
    use super::{Detail, Observed, Thread};
    use crate::testing::TempRepo;
    use serde_json::json;

    fn thread(id: &str, run: &str, status: &str, pending: bool, parent: Option<&str>) -> Thread {
        serde_json::from_value(json!({
            "threadId": id, "latestRunId": run, "status": status,
            "parentThreadId": parent, "pendingBackgroundTasks": if pending { vec![json!({"id": "task"})] } else { vec![] }
        })).unwrap()
    }

    #[test]
    fn t3_watches_new_root_completions_once_after_background_work() {
        let mut watch = Observed::default();
        let mut delivered = Vec::new();
        let mut deliver = |id: &str, run: &str| {
            delivered.push((id.to_owned(), run.to_owned()));
            Ok(true)
        };
        watch
            .update(
                vec![thread("project", "old", "completed", false, None)],
                &mut deliver,
            )
            .unwrap();
        watch
            .update(
                vec![
                    thread("project", "new", "completed", true, None),
                    thread("child", "child-run", "completed", false, Some("project")),
                    thread("failure", "failed-run", "failed", false, None),
                ],
                &mut deliver,
            )
            .unwrap();
        for _ in 0..2 {
            watch
                .update(
                    vec![thread("project", "new", "completed", false, None)],
                    &mut deliver,
                )
                .unwrap();
        }
        assert_eq!(delivered, [("project".into(), "new".into())]);
    }

    #[test]
    fn t3_matches_worktrees_and_uses_only_current_run_messages() {
        let repo = TempRepo::new();
        let other = TempRepo::new();
        let detail: Detail = serde_json::from_value(json!({
            "thread": {"threadId": "t", "latestRunId": "new", "status": "completed", "worktreePath": repo.path},
            "messages": [
                {"role":"assistant", "runId":"old", "text":"Old reply"},
                {"role":"user", "runId":"new", "text":"Update notes"},
                {"role":"assistant", "runId":"new", "text":"Done"}
            ]
        })).unwrap();
        assert!(detail.repository(&repo.path).unwrap().is_some());
        assert!(detail.repository(&other.path).unwrap().is_none());
        let session = detail.session("new");
        assert_eq!(session.request.as_deref(), Some("Update notes"));
        assert_eq!(session.agent_message.as_deref(), Some("Done"));
        assert_eq!(detail.session("another").agent_message, None);
    }
}
