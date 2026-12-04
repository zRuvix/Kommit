mod actions;
mod command;
mod github;
mod state;

use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

use command::{capture, git, run};
pub use github::{NewRelease, RepoEdit, Visibility, gh_installed};

pub const CONTEXT_LIMIT: usize = 32 * 1024;
pub const DISPLAY_LIMIT: usize = 64 * 1024;

pub struct Repository {
    root: PathBuf,
}

#[derive(PartialEq, Eq)]
pub struct StagedState {
    reference: String,
    head: String,
    tree: String,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Diff {
    Staged,
    Working,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffFormat {
    #[default]
    Patch,
    Summary,
}

impl Diff {
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "" | "staged" => Ok(Self::Staged),
            "working" => Ok(Self::Working),
            _ => bail!("Choose a diff with /diff staged or /diff working."),
        }
    }
}

impl Repository {
    pub fn discover(directory: &Path) -> Result<Self> {
        let output = run(directory, &["rev-parse", "--show-toplevel"], 16 * 1024)?;
        Ok(Self {
            root: PathBuf::from(output.trim_end_matches(['\r', '\n'])),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn branch(&self) -> Result<String> {
        let branch = run(&self.root, &["branch", "--show-current"], 4096)?;
        if branch.trim().is_empty() {
            Ok("detached HEAD".into())
        } else {
            Ok(branch.trim_end().into())
        }
    }

    pub fn status(&self, limit: usize) -> Result<String> {
        run(&self.root, &["status", "--short", "--branch"], limit)
    }

    pub fn diff(&self, kind: Diff, limit: usize) -> Result<String> {
        self.scoped_diff(kind, DiffFormat::Patch, None, limit)
    }

    pub fn scoped_diff(
        &self,
        kind: Diff,
        format: DiffFormat,
        path: Option<&str>,
        limit: usize,
    ) -> Result<String> {
        let mut args = vec![
            "--literal-pathspecs",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
        ];
        if matches!(kind, Diff::Staged) {
            args.push("--cached");
        }
        match format {
            DiffFormat::Patch => args.push("--patch"),
            DiffFormat::Summary => args.extend(["--stat", "--compact-summary"]),
        }
        args.push("--");
        if let Some(path) = path {
            args.push(relative_path(path)?);
        }
        run(&self.root, &args, limit)
    }

    pub fn log(&self, limit: usize, output_limit: usize) -> Result<String> {
        if self.resolve_commit("HEAD")?.is_none() {
            return Ok("No commits on the current branch yet.".into());
        }
        let count = format!("--max-count={limit}");
        run(
            &self.root,
            &["log", &count, "--no-show-signature", "--format=%h %s"],
            output_limit,
        )
    }

    pub fn branches(&self, limit: usize) -> Result<String> {
        run(
            &self.root,
            &[
                "for-each-ref",
                "--sort=refname",
                "--format=%(HEAD) %(refname:short) %(objectname:short)",
                "refs/heads",
                "refs/remotes",
            ],
            limit,
        )
    }

    pub fn show_commit(&self, revision: &str, limit: usize) -> Result<String> {
        let id = self
            .resolve_commit(revision)?
            .context("Commit revision was not found.")?;
        run(
            &self.root,
            &[
                "show",
                "--format=medium",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--no-show-signature",
                "--no-notes",
                &id,
                "--",
            ],
            limit,
        )
    }

    pub fn compare(&self, base: &str, head: &str, limit: usize) -> Result<String> {
        let base = self
            .resolve_commit(base)?
            .context("Base revision was not found.")?;
        let head = self
            .resolve_commit(head)?
            .context("Head revision was not found.")?;
        self.diff_commits(&base, &head, limit)
    }

    pub fn staged_files(&self) -> Result<String> {
        run(
            &self.root,
            &["diff", "--cached", "--name-status", "--no-ext-diff", "--"],
            DISPLAY_LIMIT,
        )
    }

    pub fn staged_state(&self) -> Result<StagedState> {
        ensure!(
            self.operations()?
                .into_iter()
                .all(|operation| operation == state::Operation::Bisect),
            "Finish the Git operation in progress before using /commit."
        );
        let reference = run(
            &self.root,
            &["rev-parse", "--symbolic-full-name", "HEAD"],
            4096,
        )
        .or_else(|_| run(&self.root, &["symbolic-ref", "HEAD"], 4096))?;
        let head = self.resolve_commit("HEAD")?.unwrap_or_default();
        let tree = run(&self.root, &["write-tree"], 4096)?;
        Ok(StagedState {
            reference: reference.trim_end().into(),
            head,
            tree: tree.trim_end().into(),
        })
    }

    pub fn commit(&self, expected: &StagedState, message: &str) -> Result<String> {
        ensure!(
            self.staged_state()? == *expected,
            "The branch or staged content changed. Run /commit to review the new state."
        );
        let status = git(&self.root)
            .args(["commit", "-m", message])
            .status()
            .context("Could not run git commit")?;
        ensure!(status.success(), "git commit exited with {status}.");
        let id = run(&self.root, &["rev-parse", "--verify", "HEAD"], 4096)?;
        let commit_tree = run(&self.root, &["rev-parse", "--verify", "HEAD^{tree}"], 4096)?;
        ensure!(
            commit_tree.trim_end() == expected.tree,
            "Commit {} was created with a different tree. Review it with git show.",
            id.trim_end()
        );
        Ok(id.trim_end().into())
    }

    pub fn pr_diff(&self, base: Option<&str>) -> Result<(String, String)> {
        let head = self
            .resolve_commit("HEAD")?
            .context("The branch needs a commit before you can draft a pull request.")?;
        let (name, id) = match base {
            Some(name) => {
                let id = self
                    .resolve_commit(name)?
                    .context("Base revision was not found.")?;
                (name.to_owned(), id)
            }
            None => {
                let mut resolved = None;
                for name in ["origin/HEAD", "main", "master"] {
                    if let Some(id) = self.resolve_commit(name)? {
                        resolved = Some((name.to_owned(), id));
                        break;
                    }
                }
                resolved.context("Choose a base with /pr <branch> or kommit pr --base <branch>.")?
            }
        };
        let diff = self.diff_commits(&id, &head, CONTEXT_LIMIT)?;
        ensure!(
            !diff.trim().is_empty(),
            "There are no changes against {name}."
        );
        Ok((name, diff))
    }

    fn diff_commits(&self, base: &str, head: &str, limit: usize) -> Result<String> {
        let range = format!("{base}...{head}");
        run(
            &self.root,
            &[
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                &range,
                "--",
            ],
            limit,
        )
    }

    fn resolve_commit(&self, revision: &str) -> Result<Option<String>> {
        let revision = format!("{revision}^{{commit}}");
        let command = [
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &revision,
        ];
        let output = capture(&self.root, &command, 4096)?;
        match output.status.code() {
            Some(0) => Ok(Some(output.stdout.trim_end().into())),
            Some(1) => Ok(None),
            _ => bail!("{}", output.failure(&command)),
        }
    }
}

/// Accepts only a plain relative path that stays inside the repository.
pub(crate) fn relative_path(path: &str) -> Result<&str> {
    let path = path.trim();
    ensure!(
        !path.is_empty()
            && !path.contains('\0')
            && Path::new(path)
                .components()
                .all(|component| matches!(component, Component::Normal(_) | Component::CurDir)),
        "Choose a relative path inside the repository: {path}"
    );
    Ok(path)
}
