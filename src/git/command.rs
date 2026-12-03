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
    pub fn failure(&self, args: &[&str]) -> String {
        if self.stderr.trim().is_empty() {
            format!("git {} exited with {}.", args[0], self.status)
        } else {
            self.stderr.trim().into()
        }
    }
}

pub(super) fn git(root: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(root)
        .arg("--no-pager")
        .env_remove("GITBOT_API_KEY");
    command
}

pub(super) fn run(root: &Path, args: &[&str], limit: usize) -> Result<String> {
    let output = capture(root, args, limit)?;
    ensure!(output.status.success(), "{}", output.failure(args));
    Ok(output.stdout)
}

pub(super) fn capture(root: &Path, args: &[&str], limit: usize) -> Result<Output> {
    let mut child = git(root)
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Could not start Git. Make sure git is installed and on PATH.")?;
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
