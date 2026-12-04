use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::thread;

use anyhow::{Context, Result, ensure};

pub(super) struct Output {
    pub status: ExitStatus,
    pub stdout: String,
    stderr: String,
}

impl Output {
    pub fn stderr(&self) -> &str {
        &self.stderr
    }

    pub fn failure(&self, args: &[&str]) -> String {
        if self.stderr.trim().is_empty() {
            format!("git {} exited with {}.", args[0], self.status)
        } else {
            self.stderr.trim().into()
        }
    }
}

fn git(root: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(root)
        .arg("--no-pager")
        .env_remove("KOMMIT_API_KEY");
    hide_window(&mut command);
    command
}

/// Keeps Windows from opening a console window for each Git process when the
/// caller has none, such as the desktop app or a background run.
#[cfg(windows)]
pub(crate) fn hide_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
pub(crate) fn hide_window(_: &mut Command) {}

pub(super) fn run(root: &Path, args: &[&str], limit: usize) -> Result<String> {
    let output = capture(root, args, limit)?;
    ensure!(output.status.success(), "{}", output.failure(args));
    Ok(output.stdout)
}

pub(super) fn capture(root: &Path, args: &[&str], limit: usize) -> Result<Output> {
    let mut command = git(root);
    command
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(args);
    collect(
        command,
        limit,
        "Could not start Git. Make sure git is installed and on PATH.",
    )
}

fn collect(mut command: Command, limit: usize, missing: &'static str) -> Result<Output> {
    let mut child = command
        // Fail fast instead of waiting on a credential or editor prompt nobody can see.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .env("GCM_INTERACTIVE", "never")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context(missing)?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    thread::scope(|scope| {
        let stderr = scope.spawn(|| read_output(stderr, 8 * 1024));
        let stdout = read_output(stdout, limit);
        let status = child.wait()?;
        Ok(Output {
            status,
            stdout: stdout?,
            stderr: stderr.join().unwrap()?,
        })
    })
}

fn read_output(mut source: impl Read, limit: usize) -> Result<String> {
    let mut bytes = Vec::new();
    source
        .by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    let limited = bytes.len() > limit;
    if limited {
        bytes.truncate(limit);
        io::copy(&mut source, &mut io::sink())?;
    }
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if limited {
        text.push_str("\n[Git output truncated.]\n");
    }
    Ok(text)
}
