//! Remotes and GitHub through the `gh` CLI. Kommit never handles tokens itself:
//! `gh` uses the account the user signed in with via `gh auth login`.

use std::path::Path;
use std::sync::OnceLock;

use anyhow::{Result, bail, ensure};

use super::command::{Output, gh};
use super::{Repository, relative_path};

const GH_LIMIT: usize = 16 * 1024;

#[derive(Default)]
pub struct NewRelease {
    pub tag: String,
    pub title: Option<String>,
    pub notes: Option<String>,
    pub generate_notes: bool,
    pub draft: bool,
    pub prerelease: bool,
    pub target: Option<String>,
    pub assets: Vec<String>,
}

#[derive(Default)]
pub struct RepoEdit {
    pub visibility: Option<Visibility>,
    pub description: Option<String>,
    pub homepage: Option<String>,
    pub default_branch: Option<String>,
    pub add_topics: Vec<String>,
    pub remove_topics: Vec<String>,
}

#[derive(Clone, Copy)]
pub enum Visibility {
    Private,
    Public,
    Internal,
}

impl Visibility {
    pub fn parse(value: Option<&str>) -> Result<Self> {
        match value.map(str::trim) {
            None | Some("" | "private") => Ok(Self::Private),
            Some("public") => Ok(Self::Public),
            Some("internal") => Ok(Self::Internal),
            Some(other) => bail!("Visibility must be private, public, or internal, not {other}."),
        }
    }

    fn flag(self) -> &'static str {
        match self {
            Self::Private => "--private",
            Self::Public => "--public",
            Self::Internal => "--internal",
        }
    }
}

/// Whether `gh` is installed. Checked once per process.
pub fn gh_installed() -> bool {
    static INSTALLED: OnceLock<bool> = OnceLock::new();
    *INSTALLED.get_or_init(|| {
        gh(Path::new("."), &["--version"], 1024).is_ok_and(|output| output.status.success())
    })
}

impl Repository {
    pub fn remotes(&self) -> Result<String> {
        let remotes = self.act(&["remote", "-v"])?;
        Ok(if remotes.is_empty() {
            "This repository has no remotes.".into()
        } else {
            remotes
        })
    }

    /// Adds a remote, or points an existing one at a new URL when `replace` is set.
    pub fn set_remote(&self, name: &str, url: &str, replace: bool) -> Result<String> {
        check_remote_name(name)?;
        let url = url.trim();
        ensure!(
            !url.is_empty()
                && !url.starts_with('-')
                && !url.chars().any(char::is_whitespace)
                && ["https://", "http://", "ssh://", "git://", "file://", "git@"]
                    .iter()
                    .any(|prefix| url.starts_with(prefix)),
            "Use a remote URL such as https://github.com/owner/repo.git or git@github.com:owner/repo.git."
        );
        let exists = self.act(&["remote"])?.lines().any(|line| line == name);
        if exists {
            ensure!(
                replace,
                "Remote {name} already exists. Set replace to true to change its URL, or pick another name."
            );
            self.act(&["remote", "set-url", name, url])?;
        } else {
            self.act(&["remote", "add", name, url])?;
        }
        self.remotes()
    }

    pub fn gh_auth_status(&self) -> Result<String> {
        let output = self.gh(&["auth", "status"])?;
        // gh masks tokens already; drop the line anyway so nothing token-shaped reaches the model.
        let text = combined(&output)
            .lines()
            .filter(|line| !line.trim_start().starts_with("- Token"))
            .collect::<Vec<_>>()
            .join("\n");
        if output.status.success() {
            Ok(text)
        } else {
            bail!("{text}\nThe user needs to run gh auth login in their own terminal.")
        }
    }

    pub fn gh_repo_view(&self) -> Result<String> {
        self.gh_checked(&[
            "repo",
            "view",
            "--json",
            "nameWithOwner,url,visibility,defaultBranchRef,description,isFork",
        ])
    }

    pub fn gh_repo_create(
        &self,
        name: &str,
        visibility: Visibility,
        description: Option<&str>,
        remote: Option<&str>,
        push: bool,
    ) -> Result<String> {
        let name = name.trim();
        ensure!(
            valid_repo_name(name),
            "Use a repository name like my-tool or owner/my-tool."
        );
        let remote = remote
            .map(str::trim)
            .filter(|remote| !remote.is_empty())
            .unwrap_or("origin");
        check_remote_name(remote)?;
        ensure!(
            !self.act(&["remote"])?.lines().any(|line| line == remote),
            "Remote {remote} already exists. Use gh_repo_view to see where it points, or pass another remote name."
        );
        if push {
            ensure!(
                self.resolve_commit("HEAD")?.is_some(),
                "There are no commits to push yet. Commit first, or create the repository with push set to false."
            );
        }
        let remote_flag = format!("--remote={remote}");
        let mut args = vec![
            "repo",
            "create",
            name,
            visibility.flag(),
            "--source=.",
            remote_flag.as_str(),
        ];
        let description = description
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(|text| format!("--description={text}"));
        if let Some(description) = &description {
            args.push(description);
        }
        if push {
            args.push("--push");
        }
        let output = self.gh_checked(&args)?;
        Ok(format!("{output}\n\n{}", self.remotes()?).trim().to_owned())
    }

    /// Changes settings of the GitHub repository for this checkout. Returns the updated summary.
    pub fn gh_repo_edit(&self, edit: &RepoEdit) -> Result<String> {
        let mut flags = Vec::new();
        if let Some(visibility) = edit.visibility {
            flags.push(format!("--visibility={}", &visibility.flag()[2..]));
            flags.push("--accept-visibility-change-consequences".into());
        }
        if let Some(description) = &edit.description {
            flags.push(format!("--description={}", description.trim()));
        }
        if let Some(homepage) = &edit.homepage {
            let homepage = homepage.trim();
            ensure!(
                homepage.is_empty()
                    || homepage.starts_with("https://")
                    || homepage.starts_with("http://"),
                "The homepage must be an http or https URL."
            );
            flags.push(format!("--homepage={homepage}"));
        }
        if let Some(branch) = &edit.default_branch {
            ensure!(
                self.run_git(&["check-ref-format", "--branch", branch])?
                    .status
                    .success()
                    && !branch.starts_with('-'),
                "{branch} is not a valid branch name."
            );
            flags.push(format!("--default-branch={branch}"));
        }
        for (flag, topics) in [
            ("--add-topic", &edit.add_topics),
            ("--remove-topic", &edit.remove_topics),
        ] {
            for topic in topics {
                let topic = topic.trim().to_ascii_lowercase();
                ensure!(
                    !topic.is_empty()
                        && topic.len() <= 50
                        && !topic.starts_with('-')
                        && topic
                            .chars()
                            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-'),
                    "Topics use lowercase letters, digits, and hyphens: {topic}"
                );
                flags.push(format!("{flag}={topic}"));
            }
        }
        ensure!(!flags.is_empty(), "Pass at least one setting to change.");
        let mut args = vec!["repo", "edit"];
        args.extend(flags.iter().map(String::as_str));
        self.gh_checked(&args)?;
        Ok(format!(
            "Repository updated.
{}",
            self.gh_repo_view()?
        ))
    }

    pub fn gh_release_list(&self) -> Result<String> {
        let output = self.gh_checked(&[
            "release",
            "list",
            "--limit=20",
            "--json",
            "tagName,name,isDraft,isPrerelease,isLatest,publishedAt",
        ])?;
        Ok(if output.trim() == "[]" {
            "This repository has no releases.".into()
        } else {
            output
        })
    }

    pub fn gh_release_view(&self, tag: Option<&str>) -> Result<String> {
        let mut args = vec!["release", "view"];
        if let Some(tag) = tag.map(str::trim).filter(|tag| !tag.is_empty()) {
            self.check_tag(tag)?;
            args.extend(["--", tag]);
        }
        args.splice(
            2..2,
            [
                "--json",
                "tagName,name,isDraft,isPrerelease,publishedAt,targetCommitish,url,body,assets",
            ],
        );
        self.gh_checked(&args)
    }

    /// Publishes a release, creating the tag on GitHub from `target` when it does not exist yet.
    pub fn gh_release_create(&self, release: &NewRelease) -> Result<String> {
        let tag = release.tag.trim();
        self.check_tag(tag)?;
        let assets = self.asset_paths(&release.assets)?;
        let mut flags = Vec::new();
        if let Some(title) = release
            .title
            .as_deref()
            .map(str::trim)
            .filter(|title| !title.is_empty())
        {
            flags.push(format!("--title={title}"));
        }
        match release
            .notes
            .as_deref()
            .map(str::trim)
            .filter(|notes| !notes.is_empty())
        {
            Some(notes) => {
                flags.push(format!("--notes={notes}"));
                if release.generate_notes {
                    flags.push("--generate-notes".into());
                }
            }
            // gh requires notes in non-interactive mode; let GitHub write them.
            None => flags.push("--generate-notes".into()),
        }
        if release.draft {
            flags.push("--draft".into());
        }
        if release.prerelease {
            flags.push("--prerelease".into());
        }
        if let Some(target) = release
            .target
            .as_deref()
            .map(str::trim)
            .filter(|target| !target.is_empty())
        {
            ensure!(
                !target.starts_with('-') && !target.chars().any(char::is_whitespace),
                "Use a branch name or full commit SHA as the target."
            );
            flags.push(format!("--target={target}"));
        }
        let mut args = vec!["release", "create"];
        args.extend(flags.iter().map(String::as_str));
        args.extend(["--", tag]);
        args.extend(assets.iter().map(String::as_str));
        let output = self.gh_checked(&args)?;
        Ok(format!(
            "{output}\nThe tag exists on GitHub; run git_fetch to get it locally."
        ))
    }

    /// Adds files to an existing release. Never replaces assets that already exist.
    pub fn gh_release_upload(&self, tag: &str, assets: &[String]) -> Result<String> {
        let tag = tag.trim();
        self.check_tag(tag)?;
        ensure!(!assets.is_empty(), "List at least one file to upload.");
        let assets = self.asset_paths(assets)?;
        let mut args = vec!["release", "upload", "--", tag];
        args.extend(assets.iter().map(String::as_str));
        let output = self.gh_checked(&args)?;
        Ok(if output.is_empty() {
            format!("Uploaded {} to release {tag}.", assets.join(", "))
        } else {
            output
        })
    }

    fn check_tag(&self, tag: &str) -> Result<()> {
        ensure!(
            !tag.is_empty()
                && !tag.starts_with('-')
                && self
                    .run_git(&["check-ref-format", &format!("refs/tags/{tag}")])?
                    .status
                    .success(),
            "{tag} is not a valid tag name. Use something like v1.2.0."
        );
        Ok(())
    }

    /// Release assets must be existing files inside the working tree.
    fn asset_paths(&self, assets: &[String]) -> Result<Vec<String>> {
        ensure!(assets.len() <= 20, "Upload at most 20 files at a time.");
        let root = self.root.canonicalize()?;
        assets
            .iter()
            .map(|asset| {
                let relative = relative_path(asset)?;
                // gh reads "file#label" as a display label, so a literal # would be misread.
                ensure!(
                    !relative.contains('#'),
                    "Asset paths cannot contain #: {relative}"
                );
                let full = root
                    .join(relative)
                    .canonicalize()
                    .map_err(|_| anyhow::anyhow!("{relative} does not exist. Build it first."))?;
                ensure!(
                    full.starts_with(&root)
                        && !full.starts_with(root.join(".git"))
                        && full.is_file(),
                    "{relative} must be a file inside the repository."
                );
                Ok(relative.replace('\\', "/"))
            })
            .collect()
    }

    pub fn gh_pr_list(&self, state: Option<&str>) -> Result<String> {
        let state = match state.map(str::trim) {
            None | Some("") => "open",
            Some(state @ ("open" | "closed" | "merged" | "all")) => state,
            Some(other) => bail!("State must be open, closed, merged, or all, not {other}."),
        };
        let state = format!("--state={state}");
        let output = self.gh_checked(&[
            "pr",
            "list",
            &state,
            "--limit=20",
            "--json",
            "number,title,headRefName,baseRefName,state,isDraft,url",
        ])?;
        Ok(if output.trim() == "[]" {
            "No pull requests match.".into()
        } else {
            output
        })
    }

    pub fn gh_pr_view(&self, number: Option<u64>) -> Result<String> {
        let number = number.map(|number| number.to_string());
        let mut args = vec!["pr", "view"];
        if let Some(number) = &number {
            args.push(number);
        }
        args.extend([
            "--json",
            "number,title,state,isDraft,url,headRefName,baseRefName,mergeable,reviewDecision,statusCheckRollup,body",
        ]);
        self.gh_checked(&args)
    }

    pub fn gh_pr_create(
        &self,
        title: &str,
        body: Option<&str>,
        base: Option<&str>,
        draft: bool,
    ) -> Result<String> {
        let title = title.trim();
        ensure!(
            !title.is_empty() && !title.contains('\n'),
            "Give the pull request a one-line title."
        );
        let branch = self.act(&["branch", "--show-current"])?;
        ensure!(
            !branch.is_empty(),
            "HEAD is detached. Switch to a branch first."
        );
        let upstream =
            self.run_git(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"])?;
        ensure!(
            upstream.status.success(),
            "Branch {branch} has no upstream. Push it with git_push first."
        );
        let title = format!("--title={title}");
        let body = format!("--body={}", body.unwrap_or_default().trim());
        let mut args = vec!["pr", "create", title.as_str(), body.as_str()];
        let base = base
            .map(str::trim)
            .filter(|base| !base.is_empty())
            .map(|base| format!("--base={base}"));
        if let Some(base) = &base {
            args.push(base);
        }
        if draft {
            args.push("--draft");
        }
        self.gh_checked(&args)
    }

    fn gh(&self, args: &[&str]) -> Result<Output> {
        ensure!(
            gh_installed(),
            "The GitHub CLI (gh) is not installed. Install it from https://cli.github.com and run gh auth login."
        );
        gh(&self.root, args, GH_LIMIT)
    }

    fn gh_checked(&self, args: &[&str]) -> Result<String> {
        let output = self.gh(args)?;
        let text = combined(&output);
        if output.status.success() {
            Ok(text)
        } else if text.contains("gh auth login") || text.contains("not logged in") {
            bail!("{text}\nThe user needs to run gh auth login in their own terminal.")
        } else if text.is_empty() {
            bail!("gh {} exited with {}.", args[0], output.status)
        } else {
            bail!("{text}")
        }
    }
}

fn combined(output: &Output) -> String {
    format!("{}\n{}", output.stdout.trim(), output.stderr().trim())
        .trim()
        .to_owned()
}

fn check_remote_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && !name.starts_with(['-', '.'])
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.')),
        "{name} is not a valid remote name."
    );
    Ok(())
}

fn valid_repo_name(name: &str) -> bool {
    let part = |part: &str| {
        !part.is_empty()
            && !part.starts_with(['-', '.'])
            && part
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    };
    match name.split_once('/') {
        Some((owner, repo)) => part(owner) && part(repo),
        None => part(name),
    }
}

#[cfg(test)]
mod tests {
    use super::{check_remote_name, valid_repo_name};
    use crate::git::Repository;
    use crate::testing::TempRepo;

    #[test]
    fn validates_names() {
        assert!(valid_repo_name("kommit"));
        assert!(valid_repo_name("zRuvix/kommit.rs"));
        assert!(!valid_repo_name("-x"));
        assert!(!valid_repo_name("a/b/c"));
        assert!(!valid_repo_name("has space"));
        assert!(check_remote_name("upstream").is_ok());
        assert!(check_remote_name("--force").is_err());
    }

    #[test]
    fn repo_edit_validates_before_calling_github() {
        let fixture = TempRepo::new();
        let repo = Repository::discover(fixture.root()).unwrap();
        let error = |edit: super::RepoEdit| repo.gh_repo_edit(&edit).unwrap_err().to_string();
        assert!(error(super::RepoEdit::default()).contains("at least one"));
        assert!(
            error(super::RepoEdit {
                add_topics: vec!["bad topic".into()],
                ..Default::default()
            })
            .contains("Topics")
        );
        assert!(
            error(super::RepoEdit {
                homepage: Some("javascript:alert(1)".into()),
                ..Default::default()
            })
            .contains("http")
        );
        assert!(
            error(super::RepoEdit {
                default_branch: Some("--force".into()),
                ..Default::default()
            })
            .contains("not a valid branch")
        );
    }

    #[test]
    fn release_inputs_are_checked_before_calling_github() {
        let fixture = TempRepo::new();
        fixture.write("dist/app.zip", "zip");
        let repo = Repository::discover(fixture.root()).unwrap();
        let create = |tag: &str, assets: &[&str]| {
            repo.gh_release_create(&super::NewRelease {
                tag: tag.into(),
                assets: assets.iter().map(|asset| (*asset).to_owned()).collect(),
                ..Default::default()
            })
            .unwrap_err()
            .to_string()
        };
        assert!(create("--draft", &[]).contains("not a valid tag"));
        assert!(create("v1 .0", &[]).contains("not a valid tag"));
        assert!(create("v1.0.0", &["missing.zip"]).contains("does not exist"));
        assert!(create("v1.0.0", &["../outside.zip"]).contains("relative path"));
        assert!(create("v1.0.0", &["dist"]).contains("must be a file"));
        assert_eq!(
            repo.asset_paths(&["dist/app.zip".into()]).unwrap(),
            ["dist/app.zip"]
        );
        assert!(repo.gh_release_upload("v1.0.0", &[]).is_err());
    }

    #[test]
    fn adds_and_replaces_remotes() {
        let fixture = TempRepo::new();
        let repo = Repository::discover(fixture.root()).unwrap();
        assert!(repo.remotes().unwrap().contains("no remotes"));
        repo.set_remote("origin", "https://github.com/a/b.git", false)
            .unwrap();
        assert!(
            repo.set_remote("origin", "https://github.com/a/c.git", false)
                .is_err()
        );
        let after = repo
            .set_remote("origin", "https://github.com/a/c.git", true)
            .unwrap();
        assert!(after.contains("a/c.git") && !after.contains("a/b.git"));
        assert!(repo.set_remote("x", "--upload-pack=evil", false).is_err());
        assert!(repo.set_remote("x", "not a url", false).is_err());
        assert!(
            repo.gh_repo_create("new", super::Visibility::Private, None, None, false)
                .unwrap_err()
                .to_string()
                .contains("already exists")
        );
    }
}
