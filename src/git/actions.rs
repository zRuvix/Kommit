//! Git operations that change the repository. Each one is non-interactive,
//! refuses to discard work, and returns Git's own output so the model can see
//! exactly what happened.

use std::fs::File;
use std::io::Read;

use anyhow::{Context, Result, bail, ensure};

use super::command::capture;
use super::{Repository, relative_path};

const ACTION_LIMIT: usize = 16 * 1024;

impl Repository {
    pub fn stage(&self, paths: &[String], all: bool) -> Result<String> {
        ensure!(
            all || !paths.is_empty(),
            "Pass at least one path, or set all to true."
        );
        let mut args = vec!["--literal-pathspecs", "add"];
        if all {
            args.push("--all");
        }
        args.push("--");
        for path in paths {
            args.push(relative_path(path)?);
        }
        self.act(&args)?;
        self.staged_summary()
    }

    pub fn unstage(&self, paths: &[String], all: bool) -> Result<String> {
        ensure!(
            all || !paths.is_empty(),
            "Pass at least one path, or set all to true."
        );
        let mut args = vec!["--literal-pathspecs", "reset", "-q"];
        if !all {
            args.push("--");
            for path in paths {
                args.push(relative_path(path)?);
            }
        }
        if self.resolve_commit("HEAD")?.is_none() {
            // An unborn branch has nothing to reset to; drop the paths from the index instead.
            args = vec!["--literal-pathspecs", "rm", "--cached", "-r", "-q", "--"];
            if all {
                args.push(".");
            } else {
                for path in paths {
                    args.push(relative_path(path)?);
                }
            }
        }
        self.act(&args)?;
        self.staged_summary()
    }

    pub fn commit_staged(&self, subject: &str, body: Option<&str>) -> Result<String> {
        let subject = subject.trim();
        ensure!(
            !subject.is_empty() && !subject.contains('\n') && subject.chars().count() <= 200,
            "The commit subject must be one line of 1 to 200 characters."
        );
        ensure!(
            self.operations()?
                .into_iter()
                .all(|operation| operation == super::state::Operation::Bisect),
            "A Git operation is in progress. Resolve it before committing."
        );
        let staged = self.run_git(&["diff", "--cached", "--quiet", "--exit-code"])?;
        ensure!(
            !staged.status.success(),
            "Nothing is staged. Stage changes with git_stage first."
        );
        let names = self.act(&["diff", "--cached", "--name-only", "--no-renames", "-z"])?;
        let secrets: Vec<&str> = names
            .split('\0')
            .filter(|path| looks_like_secret(path))
            .collect();
        ensure!(
            secrets.is_empty(),
            "Refusing to commit files that look like secrets: {}. Unstage them with git_unstage and tell the user.",
            secrets.join(", ")
        );
        let mut args = vec!["commit", "--no-edit", "-m", subject];
        let body = body.map(str::trim).filter(|body| !body.is_empty());
        if let Some(body) = body {
            args.extend(["-m", body]);
        }
        let output = self.act(&args)?;
        let summary = self.act(&[
            "log",
            "-1",
            "--no-show-signature",
            "--stat",
            "--format=%H%n%s",
        ])?;
        Ok(format!("{output}\n{summary}").trim().to_owned())
    }

    pub fn create_branch(&self, name: &str, start: Option<&str>, switch: bool) -> Result<String> {
        self.check_branch_name(name)?;
        let start = match start.map(str::trim).filter(|start| !start.is_empty()) {
            Some(start) => Some(
                self.resolve_commit(start)?
                    .with_context(|| format!("Start point {start} was not found."))?,
            ),
            None => None,
        };
        let mut args = if switch {
            vec!["switch", "-c", name]
        } else {
            vec!["branch", "--", name]
        };
        if let Some(start) = &start {
            args.push(start);
        }
        let output = self.act(&args)?;
        Ok(format!(
            "{output}\nBranch {name} created{}.",
            if switch { " and checked out" } else { "" }
        )
        .trim()
        .to_owned())
    }

    pub fn switch_branch(&self, name: &str) -> Result<String> {
        ensure!(
            !name.is_empty() && !name.starts_with('-'),
            "Choose an existing branch name."
        );
        let output = self.act(&["switch", name])?;
        Ok(format!("{output}\nNow on {}.", self.branch()?)
            .trim()
            .to_owned())
    }

    pub fn stash(&self, message: Option<&str>, include_untracked: bool) -> Result<String> {
        let mut args = vec!["stash", "push"];
        if include_untracked {
            args.push("--include-untracked");
        }
        if let Some(message) = message.map(str::trim).filter(|message| !message.is_empty()) {
            args.extend(["-m", message]);
        }
        self.act(&args)
    }

    pub fn stash_pop(&self) -> Result<String> {
        self.act(&["stash", "pop"])
    }

    pub fn fetch(&self, remote: Option<&str>) -> Result<String> {
        let mut args = vec!["fetch", "--prune"];
        match remote {
            Some(remote) => {
                self.check_remote(remote)?;
                args.push(remote);
            }
            None => args.push("--all"),
        }
        Ok(non_empty(self.act(&args)?, "Fetch completed."))
    }

    pub fn pull(&self) -> Result<String> {
        self.act(&["pull", "--ff-only", "--no-rebase"])
    }

    pub fn push(
        &self,
        remote: Option<&str>,
        branch: Option<&str>,
        set_upstream: bool,
    ) -> Result<String> {
        let branch = match branch {
            Some(branch) => branch.to_owned(),
            None => run_text(self, &["branch", "--show-current"])?,
        };
        ensure!(
            !branch.is_empty(),
            "HEAD is detached. Name a branch to push."
        );
        self.check_branch_name(&branch)?;
        let remote = remote.unwrap_or("origin");
        self.check_remote(remote)?;
        let mut args = vec!["push"];
        if set_upstream {
            args.push("--set-upstream");
        }
        args.extend([remote, branch.as_str()]);
        Ok(non_empty(self.act(&args)?, "Push completed."))
    }

    pub fn read_file(&self, path: &str, limit: usize) -> Result<String> {
        let relative = relative_path(path)?;
        let root = self.root.canonicalize()?;
        let full = root
            .join(relative)
            .canonicalize()
            .with_context(|| format!("{relative} does not exist in the working tree."))?;
        ensure!(
            full.starts_with(&root) && !full.starts_with(root.join(".git")),
            "Choose a file inside the repository working tree."
        );
        ensure!(full.is_file(), "{relative} is not a file.");
        let mut bytes = Vec::new();
        File::open(&full)?
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.iter().take(8000).any(|&byte| byte == 0) {
            return Ok(format!("{relative} is a binary file."));
        }
        let truncated = bytes.len() > limit;
        bytes.truncate(limit);
        let mut text = String::from_utf8_lossy(&bytes).into_owned();
        if truncated {
            text.push_str("\n[File truncated.]");
        }
        Ok(text)
    }

    fn staged_summary(&self) -> Result<String> {
        let staged = run_text(
            self,
            &["diff", "--cached", "--name-status", "--no-ext-diff", "--"],
        )?;
        Ok(if staged.is_empty() {
            "The index now matches HEAD. Nothing is staged.".into()
        } else {
            format!("Now staged:\n{staged}")
        })
    }

    fn check_branch_name(&self, name: &str) -> Result<()> {
        let output = self.run_git(&["check-ref-format", "--branch", name])?;
        ensure!(
            output.status.success() && !name.starts_with('-'),
            "{name} is not a valid branch name."
        );
        Ok(())
    }

    fn check_remote(&self, remote: &str) -> Result<()> {
        let remotes = run_text(self, &["remote"])?;
        if !remotes.lines().any(|line| line == remote) {
            if remotes.is_empty() {
                bail!("This repository has no remotes.");
            }
            bail!(
                "Unknown remote {remote}. Remotes: {}",
                remotes.replace('\n', ", ")
            );
        }
        Ok(())
    }

    pub(super) fn run_git(&self, args: &[&str]) -> Result<super::command::Output> {
        capture(&self.root, args, ACTION_LIMIT)
    }

    /// Runs a Git command and returns its combined output, or an error carrying Git's message.
    pub(super) fn act(&self, args: &[&str]) -> Result<String> {
        let output = self.run_git(args)?;
        let combined = format!("{}\n{}", output.stdout.trim(), output.stderr().trim());
        let combined = combined.trim().to_owned();
        if output.status.success() {
            Ok(combined)
        } else if combined.is_empty() {
            bail!("git {} exited with {}.", args[0], output.status)
        } else {
            bail!("{combined}")
        }
    }
}

/// Paths that commonly hold credentials. Example and template files are allowed.
pub(crate) fn looks_like_secret(path: &str) -> bool {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    if name.is_empty()
        || [".example", ".sample", ".template", ".dist", ".pub"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
    {
        return false;
    }
    name == ".env"
        || name.starts_with(".env.")
        || matches!(
            name.as_str(),
            "id_rsa"
                | "id_dsa"
                | "id_ecdsa"
                | "id_ed25519"
                | ".npmrc"
                | ".pypirc"
                | ".netrc"
                | "_netrc"
                | ".git-credentials"
                | "credentials.json"
                | "service-account.json"
                | "secrets.toml"
                | "settings.local.json"
        )
        || [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks", ".kdbx"]
            .iter()
            .any(|extension| name.ends_with(extension))
}

impl Repository {
    /// The absolute .git directory, which also works for worktrees.
    pub fn git_dir(&self) -> Result<std::path::PathBuf> {
        Ok(self.act(&["rev-parse", "--absolute-git-dir"])?.into())
    }

    /// Paths with staged, unstaged, or untracked changes, relative to the root.
    pub fn changed_paths(&self) -> Result<Vec<String>> {
        // Not act(): trimming would eat the leading space of the first status code.
        let output = self.run_git(&["status", "--porcelain=v1", "-z", "--untracked-files=all"])?;
        ensure!(
            output.status.success(),
            "git status failed: {}",
            output.stderr().trim()
        );
        let raw = output.stdout;
        let mut paths = Vec::new();
        let mut records = raw.split('\0').filter(|record| record.len() > 3);
        while let Some(record) = records.next() {
            paths.push(record[3..].to_owned());
            if record.starts_with(['R', 'C']) {
                // A rename or copy is followed by its original path.
                records.next();
            }
        }
        Ok(paths)
    }

    /// Whether .gitignore, info/exclude, or a global excludes file ignores the path.
    pub fn check_ignored(&self, path: &str) -> Result<bool> {
        let output = self.run_git(&["check-ignore", "-q", "--no-index", "--", path])?;
        match output.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => bail!("git check-ignore failed: {}", output.stderr().trim()),
        }
    }

    /// True when anything is staged, modified, or untracked (respecting .gitignore).
    pub fn has_changes(&self) -> Result<bool> {
        Ok(!self
            .act(&["status", "--porcelain", "--untracked-files=normal"])?
            .is_empty())
    }
}

fn run_text(repo: &Repository, args: &[&str]) -> Result<String> {
    Ok(repo.act(args)?.trim().to_owned())
}

fn non_empty(value: String, fallback: &str) -> String {
    if value.trim().is_empty() {
        fallback.into()
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use crate::git::Repository;
    use crate::testing::TempRepo;

    #[test]
    fn stages_unstages_and_commits_on_an_unborn_branch() {
        let fixture = TempRepo::new();
        fixture.write("a.txt", "a\n");
        fixture.write("b.txt", "b\n");
        let repo = Repository::discover(fixture.root()).unwrap();
        assert!(repo.commit_staged("Empty", None).is_err());
        assert!(
            repo.stage(&["a.txt".into(), "b.txt".into()], false)
                .unwrap()
                .contains("b.txt")
        );
        let after = repo.unstage(&["b.txt".into()], false).unwrap();
        assert!(after.contains("a.txt") && !after.contains("b.txt"));
        let result = repo.commit_staged("Add a", Some("Body text.")).unwrap();
        assert!(result.contains("Add a"));
        assert_eq!(
            fixture.git(&["log", "-1", "--format=%B"]).trim(),
            "Add a\n\nBody text."
        );
        assert!(fixture.git(&["status", "--porcelain"]).contains("?? b.txt"));
    }

    #[test]
    fn creates_switches_and_stashes() {
        let fixture = TempRepo::new();
        fixture.write("a.txt", "a\n");
        fixture.git(&["add", "a.txt"]);
        fixture.git(&["commit", "-qm", "init"]);
        let repo = Repository::discover(fixture.root()).unwrap();
        repo.create_branch("feature/x", None, true).unwrap();
        assert_eq!(repo.branch().unwrap(), "feature/x");
        assert!(repo.create_branch("bad..name", None, true).is_err());
        assert!(repo.create_branch("-x", None, true).is_err());
        repo.switch_branch("main").unwrap();
        assert_eq!(repo.branch().unwrap(), "main");
        fixture.write("a.txt", "changed\n");
        repo.stash(Some("wip"), false).unwrap();
        assert!(fixture.git(&["status", "--porcelain"]).is_empty());
        repo.stash_pop().unwrap();
        assert!(fixture.git(&["status", "--porcelain"]).contains("a.txt"));
        assert!(
            repo.push(None, None, true)
                .unwrap_err()
                .to_string()
                .contains("no remotes")
        );
    }

    #[test]
    fn refuses_to_commit_secrets() {
        let fixture = TempRepo::new();
        fixture.write(".env", "TOKEN=x");
        fixture.write(".env.example", "TOKEN=");
        let repo = Repository::discover(fixture.root()).unwrap();
        assert!(repo.has_changes().unwrap());
        repo.stage(&[], true).unwrap();
        let error = repo.commit_staged("Add env", None).unwrap_err().to_string();
        assert!(error.contains(".env") && !error.contains(".env.example"));
        repo.unstage(&[".env".into()], false).unwrap();
        repo.commit_staged("Add env example", None).unwrap();
        assert!(super::looks_like_secret("keys/server.pem"));
        assert!(super::looks_like_secret(".claude/settings.local.json"));
        assert!(!super::looks_like_secret("src/key_handler.rs"));
        assert!(!super::looks_like_secret("id_ed25519.pub"));
    }

    #[test]
    fn read_file_stays_inside_the_working_tree() {
        let fixture = TempRepo::new();
        fixture.write("dir/file.txt", "content");
        let repo = Repository::discover(fixture.root()).unwrap();
        assert_eq!(repo.read_file("dir/file.txt", 1024).unwrap(), "content");
        assert!(repo.read_file("../outside.txt", 1024).is_err());
        assert!(repo.read_file(".git/config", 1024).is_err());
        assert!(repo.read_file("/etc/passwd", 1024).is_err());
        assert!(repo.stage(&["../x".into()], false).is_err());
    }
}
