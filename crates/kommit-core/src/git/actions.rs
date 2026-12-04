//! Git operations that change the repository. Each one is non-interactive,
//! refuses to discard work, and returns Git's own output so the model can see
//! exactly what happened.

use std::fs::File;
use std::io::Read;

use anyhow::{Context, Result, bail, ensure};

use super::command::capture;
use super::state::Operation;
use super::{Repository, relative_path};

const ACTION_LIMIT: usize = 16 * 1024;
const NAMES_LIMIT: usize = 4 * 1024 * 1024;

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
        // Always pass a pathspec: a bare `git reset` would also end a merge in progress.
        let mut args = vec!["--literal-pathspecs", "reset", "-q", "--"];
        if all {
            args.push(".");
        } else {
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
                .all(|operation| operation == Operation::Bisect),
            "A Git operation is in progress. Resolve it before committing."
        );
        let staged = self.run_git(&["diff", "--cached", "--quiet", "--exit-code"])?;
        ensure!(
            !staged.status.success(),
            "Nothing is staged. Stage changes with git_stage first."
        );
        // Read every staged name: a truncated list could hide a secret (#1).
        let names = capture(
            &self.root,
            &["diff", "--cached", "--name-only", "--no-renames", "-z"],
            NAMES_LIMIT,
        )?;
        ensure!(
            names.status.success() && !names.stdout.contains("[Git output truncated.]"),
            "Too many staged files to check for secrets. Stage fewer paths at a time."
        );
        let names = names.stdout;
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

    /// Pushes the checked-out branch, never another one, to its upstream remote or
    /// to origin. Full ref names keep a tag with the branch's name out of the way.
    pub fn push_current(&self) -> Result<String> {
        let branch = run_text(self, &["branch", "--show-current"])?;
        ensure!(
            !branch.is_empty(),
            "HEAD is detached. Bots only push a checked-out branch."
        );
        let config = |key: String| -> Result<Option<String>> {
            let output = self.run_git(&["config", "--get", &key])?;
            Ok(Some(output.stdout.trim().to_owned()).filter(|value| !value.is_empty()))
        };
        let upstream = match (
            config(format!("branch.{branch}.remote"))?,
            config(format!("branch.{branch}.merge"))?,
        ) {
            (Some(remote), Some(merge)) if remote != "." => Some((remote, merge)),
            _ => None,
        };
        let (remote, target) = upstream
            .clone()
            .unwrap_or_else(|| ("origin".into(), format!("refs/heads/{branch}")));
        self.check_remote(&remote)?;
        let refspec = format!("refs/heads/{branch}:{target}");
        let mut args = vec!["push"];
        if upstream.is_none() {
            args.push("--set-upstream");
        }
        args.extend([remote.as_str(), refspec.as_str()]);
        let output = self.act(&args)?;
        Ok(non_empty(output, &format!("Pushed {branch} to {remote}.")))
    }

    pub fn remotes(&self) -> Result<String> {
        let remotes = self.act(&["remote", "-v"])?;
        Ok(if remotes.is_empty() {
            "This repository has no remotes.".into()
        } else {
            remotes
        })
    }

    /// The commit at HEAD as (full id, subject), or `None` on an unborn branch.
    pub fn head_commit(&self) -> Result<Option<(String, String)>> {
        if self.resolve_commit("HEAD")?.is_none() {
            return Ok(None);
        }
        let line = run_text(
            self,
            &["log", "-1", "--no-show-signature", "--format=%H%x09%s"],
        )?;
        Ok(line
            .split_once('\t')
            .map(|(id, subject)| (id.to_owned(), subject.to_owned())))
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

    /// The Git directory shared by every worktree, where `info/exclude` lives.
    pub fn common_dir(&self) -> Result<std::path::PathBuf> {
        Ok(self
            .act(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?
            .into())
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
    fn pushes_only_the_current_branch_even_when_a_tag_shares_its_name() {
        let remote = TempRepo::new();
        remote.git(&["config", "receive.denyCurrentBranch", "ignore"]);
        let fixture = TempRepo::new();
        let repo = Repository::discover(fixture.root()).unwrap();
        fixture.write("a.txt", "a\n");
        fixture.git(&["add", "a.txt"]);
        fixture.git(&["commit", "-qm", "init"]);
        assert!(
            repo.push_current()
                .unwrap_err()
                .to_string()
                .contains("no remotes")
        );
        fixture.git(&["remote", "add", "origin", remote.path.to_str().unwrap()]);
        fixture.git(&["branch", "other"]);
        fixture.git(&["tag", "main"]);
        repo.push_current().unwrap();
        assert_eq!(
            fixture
                .git(&["rev-parse", "--abbrev-ref", "main@{upstream}"])
                .trim(),
            "origin/main"
        );
        // With an upstream set, the next push goes there too.
        fixture.write("a.txt", "b\n");
        fixture.git(&["commit", "-qam", "second"]);
        repo.push_current().unwrap();
        assert_eq!(
            remote.git(&["log", "-1", "--format=%s", "main"]).trim(),
            "second"
        );
        assert!(remote.git(&["branch", "--list", "other"]).trim().is_empty());
        let (_, subject) = repo.head_commit().unwrap().unwrap();
        assert_eq!(subject, "second");
    }

    #[test]
    fn unstaging_everything_keeps_a_merge_in_progress() {
        let fixture = TempRepo::new();
        fixture.write("a.txt", "base\n");
        fixture.git(&["add", "a.txt"]);
        fixture.git(&["commit", "-qm", "base"]);
        fixture.git(&["switch", "-qc", "side"]);
        fixture.write("a.txt", "side\n");
        fixture.git(&["commit", "-qam", "side"]);
        fixture.git(&["switch", "-q", "main"]);
        fixture.write("a.txt", "main\n");
        fixture.git(&["commit", "-qam", "main"]);
        let merge = std::process::Command::new("git")
            .current_dir(&fixture.path)
            .args(["merge", "-q", "side"])
            .output()
            .unwrap();
        assert!(!merge.status.success(), "the merge should conflict");
        let repo = Repository::discover(fixture.root()).unwrap();
        repo.unstage(&[], true).unwrap();
        assert!(fixture.path.join(".git/MERGE_HEAD").exists());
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
