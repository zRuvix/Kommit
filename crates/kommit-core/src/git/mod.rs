mod actions;
pub(crate) mod command;
mod state;

use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

use command::{capture, run};
pub use state::Operation;

pub(crate) const CONTEXT_LIMIT: usize = 32 * 1024;
pub(crate) const DISPLAY_LIMIT: usize = 64 * 1024;

pub struct Repository {
    root: PathBuf,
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

    /// Tracked and untracked, not ignored, files, optionally under one folder.
    pub fn list_files(&self, path: Option<&str>, limit: usize) -> Result<String> {
        let mut args = vec![
            "--literal-pathspecs",
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "--deduplicate",
            "--",
        ];
        if let Some(path) = path.map(str::trim).filter(|path| !path.is_empty()) {
            args.push(relative_path(path)?);
        }
        let files = run(&self.root, &args, limit)?;
        Ok(if files.trim().is_empty() {
            "No files.".into()
        } else {
            files
        })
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

    pub(crate) fn resolve_commit(&self, revision: &str) -> Result<Option<String>> {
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
