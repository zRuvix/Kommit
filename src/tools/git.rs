use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::config::{Approval, ChatContext};
use crate::git::{Diff, DiffFormat, NewRelease, RepoEdit, Repository, Visibility, gh_installed};

use super::ToolDefinition;

const OUTPUT_LIMIT: usize = 12 * 1024;
const MAX_COMMITS: usize = 50;

pub struct GitTools<'a> {
    repo: &'a Repository,
    context: ChatContext,
    approval: Approval,
    /// Set when no one is watching: `Some(push)` limits the tools to committing and,
    /// if `push`, pushing. Nothing in this set asks for approval.
    unattended: Option<bool>,
}

/// Whether a tool call may run as is, needs the user's yes, or changes nothing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Read,
    Run,
    Confirm,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Effect {
    Read,
    Local,
    Remote,
}

#[derive(Clone, Copy)]
enum GitTool {
    Status,
    Log,
    Branches,
    Diff,
    ShowCommit,
    Compare,
    ReadFile,
    Stage,
    Unstage,
    Commit,
    CreateBranch,
    Switch,
    Stash,
    StashPop,
    Fetch,
    Pull,
    Push,
    Remotes,
    SetRemote,
    GhAuthStatus,
    GhRepoView,
    GhRepoCreate,
    GhRepoEdit,
    GhReleaseList,
    GhReleaseView,
    GhReleaseCreate,
    GhReleaseUpload,
    GhPrList,
    GhPrView,
    GhPrCreate,
}

const TOOLS: [GitTool; 30] = [
    GitTool::Status,
    GitTool::Log,
    GitTool::Branches,
    GitTool::Diff,
    GitTool::ShowCommit,
    GitTool::Compare,
    GitTool::ReadFile,
    GitTool::Stage,
    GitTool::Unstage,
    GitTool::Commit,
    GitTool::CreateBranch,
    GitTool::Switch,
    GitTool::Stash,
    GitTool::StashPop,
    GitTool::Fetch,
    GitTool::Pull,
    GitTool::Push,
    GitTool::Remotes,
    GitTool::SetRemote,
    GitTool::GhAuthStatus,
    GitTool::GhRepoView,
    GitTool::GhRepoCreate,
    GitTool::GhRepoEdit,
    GitTool::GhReleaseList,
    GitTool::GhReleaseView,
    GitTool::GhReleaseCreate,
    GitTool::GhReleaseUpload,
    GitTool::GhPrList,
    GitTool::GhPrView,
    GitTool::GhPrCreate,
];

impl<'a> GitTools<'a> {
    /// `approval` of `ReadOnly` limits the set to inspection tools.
    pub fn new(repo: &'a Repository, context: ChatContext, approval: Approval) -> Self {
        Self {
            repo,
            context,
            approval,
            unattended: None,
        }
    }

    /// The tool set for automatic runs: inspect, stage, commit, and optionally push.
    pub fn unattended(repo: &'a Repository, push: bool) -> Self {
        Self {
            repo,
            context: ChatContext::Status,
            approval: Approval::Auto,
            unattended: Some(push),
        }
    }

    pub fn definitions(&self) -> Vec<ToolDefinition> {
        TOOLS
            .into_iter()
            .filter(|tool| self.available(*tool))
            .map(|tool| tool.definition(self.context))
            .collect()
    }

    pub fn can_write(&self) -> bool {
        TOOLS
            .into_iter()
            .any(|tool| tool.effect() != Effect::Read && self.available(tool))
    }

    /// How the harness must treat a call before running it.
    pub fn gate(&self, name: &str) -> Gate {
        match find(name).map(GitTool::effect) {
            None | Some(Effect::Read) => Gate::Read,
            Some(_) if self.unattended.is_some() => Gate::Run,
            Some(_) if self.approval == Approval::Ask => Gate::Confirm,
            Some(Effect::Remote) => Gate::Confirm,
            Some(Effect::Local) => Gate::Run,
        }
    }

    pub fn run(&self, name: &str, arguments: &str) -> Result<String> {
        let tool = find(name).with_context(|| {
            format!(
                "Unknown tool {name}. Available tools: {}.",
                TOOLS
                    .into_iter()
                    .filter(|tool| self.available(*tool))
                    .map(GitTool::name)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
        ensure!(
            self.available(tool),
            "{name} is disabled by the current context or approval setting."
        );
        let repo = self.repo;
        match tool {
            GitTool::Status => {
                parse::<EmptyArgs>(name, arguments)?;
                repo.state(OUTPUT_LIMIT)
            }
            GitTool::Log => {
                let args: LogArgs = parse(name, arguments)?;
                let count = args.count.unwrap_or(10);
                ensure!(
                    (1..=MAX_COMMITS).contains(&count),
                    "Commit count must be between 1 and {MAX_COMMITS}."
                );
                repo.log(count, OUTPUT_LIMIT)
            }
            GitTool::Branches => {
                parse::<EmptyArgs>(name, arguments)?;
                repo.branches(OUTPUT_LIMIT)
            }
            GitTool::Diff => {
                let args: DiffArgs = parse(name, arguments)?;
                ensure!(
                    matches!(
                        (self.context, args.scope),
                        (ChatContext::Status | ChatContext::Repo, _)
                            | (ChatContext::Staged, Diff::Staged)
                            | (ChatContext::Working, Diff::Working)
                    ),
                    "This diff scope is disabled in the current context."
                );
                repo.scoped_diff(args.scope, args.format, args.path.as_deref(), OUTPUT_LIMIT)
            }
            GitTool::ShowCommit => {
                let args: ShowArgs = parse(name, arguments)?;
                repo.show_commit(&args.revision, OUTPUT_LIMIT)
            }
            GitTool::Compare => {
                let args: CompareArgs = parse(name, arguments)?;
                repo.compare(&args.base, &args.head, OUTPUT_LIMIT)
            }
            GitTool::ReadFile => {
                let args: PathArgs = parse(name, arguments)?;
                repo.read_file(&args.path, OUTPUT_LIMIT)
            }
            GitTool::Stage => {
                let args: PathsArgs = parse(name, arguments)?;
                repo.stage(&args.paths, args.all)
            }
            GitTool::Unstage => {
                let args: PathsArgs = parse(name, arguments)?;
                repo.unstage(&args.paths, args.all)
            }
            GitTool::Commit => {
                let args: CommitArgs = parse(name, arguments)?;
                repo.commit_staged(&args.subject, args.body.as_deref())
            }
            GitTool::CreateBranch => {
                let args: BranchArgs = parse(name, arguments)?;
                repo.create_branch(
                    &args.name,
                    args.start.as_deref(),
                    args.switch.unwrap_or(true),
                )
            }
            GitTool::Switch => {
                let args: SwitchArgs = parse(name, arguments)?;
                repo.switch_branch(&args.branch)
            }
            GitTool::Stash => {
                let args: StashArgs = parse(name, arguments)?;
                repo.stash(args.message.as_deref(), args.include_untracked)
            }
            GitTool::StashPop => {
                parse::<EmptyArgs>(name, arguments)?;
                repo.stash_pop()
            }
            GitTool::Fetch => {
                let args: RemoteArgs = parse(name, arguments)?;
                repo.fetch(args.remote.as_deref())
            }
            GitTool::Pull => {
                parse::<EmptyArgs>(name, arguments)?;
                repo.pull()
            }
            GitTool::Push => {
                let args: PushArgs = parse(name, arguments)?;
                repo.push(
                    args.remote.as_deref(),
                    args.branch.as_deref(),
                    args.set_upstream.unwrap_or(true),
                )
            }
            GitTool::Remotes => {
                parse::<EmptyArgs>(name, arguments)?;
                repo.remotes()
            }
            GitTool::SetRemote => {
                let args: SetRemoteArgs = parse(name, arguments)?;
                repo.set_remote(
                    args.name.as_deref().unwrap_or("origin"),
                    &args.url,
                    args.replace,
                )
            }
            GitTool::GhAuthStatus => {
                parse::<EmptyArgs>(name, arguments)?;
                repo.gh_auth_status()
            }
            GitTool::GhRepoView => {
                parse::<EmptyArgs>(name, arguments)?;
                repo.gh_repo_view()
            }
            GitTool::GhRepoCreate => {
                let args: RepoCreateArgs = parse(name, arguments)?;
                let folder = repo
                    .root()
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                repo.gh_repo_create(
                    args.name.as_deref().unwrap_or(&folder),
                    Visibility::parse(args.visibility.as_deref())?,
                    args.description.as_deref(),
                    args.remote.as_deref(),
                    args.push.unwrap_or(true),
                )
            }
            GitTool::GhRepoEdit => {
                let args: RepoEditArgs = parse(name, arguments)?;
                repo.gh_repo_edit(&RepoEdit {
                    visibility: args
                        .visibility
                        .as_deref()
                        .map(|value| Visibility::parse(Some(value)))
                        .transpose()?,
                    description: args.description,
                    homepage: args.homepage,
                    default_branch: args.default_branch,
                    add_topics: args.add_topics,
                    remove_topics: args.remove_topics,
                })
            }
            GitTool::GhReleaseList => {
                parse::<EmptyArgs>(name, arguments)?;
                repo.gh_release_list()
            }
            GitTool::GhReleaseView => {
                let args: ReleaseViewArgs = parse(name, arguments)?;
                repo.gh_release_view(args.tag.as_deref())
            }
            GitTool::GhReleaseCreate => {
                let args: ReleaseCreateArgs = parse(name, arguments)?;
                repo.gh_release_create(&NewRelease {
                    tag: args.tag,
                    title: args.title,
                    notes: args.notes,
                    generate_notes: args.generate_notes,
                    draft: args.draft,
                    prerelease: args.prerelease,
                    target: args.target,
                    assets: args.assets,
                })
            }
            GitTool::GhReleaseUpload => {
                let args: ReleaseUploadArgs = parse(name, arguments)?;
                repo.gh_release_upload(&args.tag, &args.assets)
            }
            GitTool::GhPrList => {
                let args: PrListArgs = parse(name, arguments)?;
                repo.gh_pr_list(args.state.as_deref())
            }
            GitTool::GhPrView => {
                let args: PrViewArgs = parse(name, arguments)?;
                repo.gh_pr_view(args.number)
            }
            GitTool::GhPrCreate => {
                let args: PrCreateArgs = parse(name, arguments)?;
                repo.gh_pr_create(
                    &args.title,
                    args.body.as_deref(),
                    args.base.as_deref(),
                    args.draft,
                )
            }
        }
    }

    fn available(&self, tool: GitTool) -> bool {
        if self.context == ChatContext::Off {
            return false;
        }
        if let Some(push) = self.unattended {
            return match tool {
                GitTool::Status
                | GitTool::Log
                | GitTool::Branches
                | GitTool::Diff
                | GitTool::ShowCommit
                | GitTool::Compare
                | GitTool::ReadFile
                | GitTool::Remotes
                | GitTool::Stage
                | GitTool::Unstage
                | GitTool::Commit => true,
                GitTool::Push => push,
                _ => false,
            };
        }
        if tool.needs_gh() && !gh_installed() {
            return false;
        }
        if tool.effect() != Effect::Read {
            return self.approval != Approval::ReadOnly;
        }
        match tool {
            GitTool::ShowCommit | GitTool::Compare | GitTool::ReadFile => {
                matches!(self.context, ChatContext::Status | ChatContext::Repo)
            }
            _ => true,
        }
    }
}

fn find(name: &str) -> Option<GitTool> {
    TOOLS.into_iter().find(|tool| tool.name() == name)
}

impl GitTool {
    fn name(self) -> &'static str {
        match self {
            Self::Status => "git_status",
            Self::Log => "git_log",
            Self::Branches => "git_branches",
            Self::Diff => "git_diff",
            Self::ShowCommit => "git_show_commit",
            Self::Compare => "git_compare",
            Self::ReadFile => "read_file",
            Self::Stage => "git_stage",
            Self::Unstage => "git_unstage",
            Self::Commit => "git_commit",
            Self::CreateBranch => "git_create_branch",
            Self::Switch => "git_switch",
            Self::Stash => "git_stash",
            Self::StashPop => "git_stash_pop",
            Self::Fetch => "git_fetch",
            Self::Pull => "git_pull",
            Self::Push => "git_push",
            Self::Remotes => "git_remotes",
            Self::SetRemote => "git_set_remote",
            Self::GhAuthStatus => "gh_auth_status",
            Self::GhRepoView => "gh_repo_view",
            Self::GhRepoCreate => "gh_repo_create",
            Self::GhRepoEdit => "gh_repo_edit",
            Self::GhReleaseList => "gh_release_list",
            Self::GhReleaseView => "gh_release_view",
            Self::GhReleaseCreate => "gh_release_create",
            Self::GhReleaseUpload => "gh_release_upload",
            Self::GhPrList => "gh_pr_list",
            Self::GhPrView => "gh_pr_view",
            Self::GhPrCreate => "gh_pr_create",
        }
    }

    fn effect(self) -> Effect {
        match self {
            Self::Status
            | Self::Log
            | Self::Branches
            | Self::Diff
            | Self::ShowCommit
            | Self::Compare
            | Self::ReadFile
            | Self::Remotes
            | Self::GhAuthStatus
            | Self::GhRepoView
            | Self::GhPrList
            | Self::GhReleaseList
            | Self::GhReleaseView
            | Self::GhPrView => Effect::Read,
            Self::Fetch
            | Self::Pull
            | Self::Push
            | Self::GhRepoCreate
            | Self::GhRepoEdit
            | Self::GhReleaseCreate
            | Self::GhReleaseUpload
            | Self::GhPrCreate => Effect::Remote,
            _ => Effect::Local,
        }
    }

    fn needs_gh(self) -> bool {
        matches!(
            self,
            Self::GhAuthStatus
                | Self::GhRepoView
                | Self::GhRepoCreate
                | Self::GhPrList
                | Self::GhPrView
                | Self::GhRepoEdit
                | Self::GhReleaseList
                | Self::GhReleaseView
                | Self::GhReleaseCreate
                | Self::GhReleaseUpload
                | Self::GhPrCreate
        )
    }

    fn definition(self, context: ChatContext) -> ToolDefinition {
        let paths = json!({
            "paths": {
                "type": "array",
                "items": {"type": "string"},
                "description": "Paths relative to the repository root. Directories are allowed."
            },
            "all": {"type": "boolean", "description": "Apply to every changed path instead of listing paths."}
        });
        let (description, properties, required): (&str, Value, &[&str]) = match self {
            Self::Status => (
                "Read the current branch, HEAD, upstream ahead/behind counts, in-progress operations, and every staged, unstaged, untracked, and conflicted path. Call again after changing the repository.",
                json!({}),
                &[],
            ),
            Self::Log => (
                "Read recent commit subjects on the current branch (default 10). Use it to match the repository's commit style.",
                json!({"count": {"type": "integer", "minimum": 1, "maximum": MAX_COMMITS}}),
                &[],
            ),
            Self::Branches => (
                "List local and remote-tracking branches with their commits.",
                json!({}),
                &[],
            ),
            Self::Diff => {
                let scopes: &[&str] = match context {
                    ChatContext::Staged => &["staged"],
                    ChatContext::Working => &["working"],
                    _ => &["staged", "working"],
                };
                (
                    "Read the patch or a per-file summary of staged changes or of unstaged changes to tracked files. Untracked files are not included; use read_file for those.",
                    json!({
                        "scope": {"type": "string", "enum": scopes},
                        "format": {"type": "string", "enum": ["patch", "summary"], "default": "patch"},
                        "path": {"type": "string", "description": "Optional path relative to the repository root."}
                    }),
                    &["scope"],
                )
            }
            Self::ShowCommit => (
                "Read a commit's message and patch by ref or commit ID.",
                json!({"revision": {"type": "string"}}),
                &["revision"],
            ),
            Self::Compare => (
                "Read the committed changes on head since its merge base with base.",
                json!({"base": {"type": "string"}, "head": {"type": "string"}}),
                &["base", "head"],
            ),
            Self::ReadFile => (
                "Read a file from the working tree, for example an untracked file before staging it.",
                json!({"path": {"type": "string", "description": "Path relative to the repository root."}}),
                &["path"],
            ),
            Self::Stage => (
                "Stage paths for the next commit (git add). Returns what is now staged.",
                paths.clone(),
                &[],
            ),
            Self::Unstage => (
                "Remove paths from the index while keeping their working-tree changes. Returns what is still staged.",
                paths,
                &[],
            ),
            Self::Commit => (
                "Commit the currently staged changes. Stage the intended paths first. Returns the new commit and its file list.",
                json!({
                    "subject": {"type": "string", "description": "One-line imperative subject, ideally under 72 characters."},
                    "body": {"type": "string", "description": "Optional body explaining why the change was made."}
                }),
                &["subject"],
            ),
            Self::CreateBranch => (
                "Create a branch, by default from HEAD, and switch to it. Uncommitted changes carry over.",
                json!({
                    "name": {"type": "string"},
                    "start": {"type": "string", "description": "Optional start point, such as main or origin/main."},
                    "switch": {"type": "boolean", "default": true}
                }),
                &["name"],
            ),
            Self::Switch => (
                "Switch to an existing branch. Git refuses if local changes would be overwritten.",
                json!({"branch": {"type": "string"}}),
                &["branch"],
            ),
            Self::Stash => (
                "Stash local changes so the working tree is clean.",
                json!({
                    "message": {"type": "string"},
                    "include_untracked": {"type": "boolean", "default": false}
                }),
                &[],
            ),
            Self::StashPop => (
                "Apply the most recent stash and drop it if it applies cleanly.",
                json!({}),
                &[],
            ),
            Self::Fetch => (
                "Fetch from a remote (default: all remotes) and prune deleted remote branches.",
                json!({"remote": {"type": "string"}}),
                &[],
            ),
            Self::Pull => (
                "Fast-forward the current branch from its upstream. Fails rather than creating a merge.",
                json!({}),
                &[],
            ),
            Self::Push => (
                "Push a branch (default: the current one) to a remote (default: origin). Never forces.",
                json!({
                    "remote": {"type": "string"},
                    "branch": {"type": "string"},
                    "set_upstream": {"type": "boolean", "default": true}
                }),
                &[],
            ),
            Self::Remotes => (
                "List the repository's remotes and their URLs.",
                json!({}),
                &[],
            ),
            Self::SetRemote => (
                "Add a remote, or change an existing remote's URL when replace is true.",
                json!({
                    "name": {"type": "string", "default": "origin"},
                    "url": {"type": "string", "description": "For example https://github.com/owner/repo.git"},
                    "replace": {"type": "boolean", "default": false}
                }),
                &["url"],
            ),
            Self::GhAuthStatus => (
                "Check which GitHub account the GitHub CLI is signed in to. Use it before GitHub actions if a call fails with an auth error.",
                json!({}),
                &[],
            ),
            Self::GhRepoView => (
                "Read the GitHub repository for this checkout: owner/name, URL, visibility, and default branch.",
                json!({}),
                &[],
            ),
            Self::GhRepoCreate => (
                "Create a GitHub repository from this local repository, add it as a remote, and by default push the current branch. Requires at least one commit to push.",
                json!({
                    "name": {"type": "string", "description": "Repository name, or owner/name to create it under an organization. Defaults to the local folder name."},
                    "visibility": {"type": "string", "enum": ["private", "public", "internal"], "default": "private"},
                    "description": {"type": "string"},
                    "remote": {"type": "string", "default": "origin"},
                    "push": {"type": "boolean", "default": true}
                }),
                &[],
            ),
            Self::GhRepoEdit => (
                "Change settings of this checkout's GitHub repository: visibility (public, private, internal), description, homepage, default branch, and topics. Pass only what should change.",
                json!({
                    "visibility": {"type": "string", "enum": ["public", "private", "internal"]},
                    "description": {"type": "string"},
                    "homepage": {"type": "string"},
                    "default_branch": {"type": "string"},
                    "add_topics": {"type": "array", "items": {"type": "string"}},
                    "remove_topics": {"type": "array", "items": {"type": "string"}}
                }),
                &[],
            ),
            Self::GhReleaseList => (
                "List the GitHub repository's releases, newest first. Use it to pick the next version number.",
                json!({}),
                &[],
            ),
            Self::GhReleaseView => (
                "Read a release's notes, target, URL, and assets. Defaults to the latest release.",
                json!({"tag": {"type": "string"}}),
                &[],
            ),
            Self::GhReleaseCreate => (
                "Publish a GitHub release. Creates the tag on GitHub from target (default: the default branch) if it does not exist, so push the commits first. Without notes, GitHub generates them from merged PRs and commits. Assets are files in the working tree, such as built binaries.",
                json!({
                    "tag": {"type": "string", "description": "Version tag such as v1.2.0. Follow the existing tag style."},
                    "title": {"type": "string", "description": "Defaults to the tag."},
                    "notes": {"type": "string", "description": "Markdown release notes."},
                    "generate_notes": {"type": "boolean", "default": false, "description": "Append GitHub-generated notes to the given notes."},
                    "draft": {"type": "boolean", "default": false},
                    "prerelease": {"type": "boolean", "default": false},
                    "target": {"type": "string", "description": "Branch or full commit SHA to tag."},
                    "assets": {"type": "array", "items": {"type": "string"}, "description": "Files to attach, relative to the repository root."}
                }),
                &["tag"],
            ),
            Self::GhReleaseUpload => (
                "Attach files to an existing release. Fails instead of replacing an asset with the same name.",
                json!({
                    "tag": {"type": "string"},
                    "assets": {"type": "array", "items": {"type": "string"}}
                }),
                &["tag", "assets"],
            ),
            Self::GhPrList => (
                "List pull requests in the GitHub repository.",
                json!({"state": {"type": "string", "enum": ["open", "closed", "merged", "all"], "default": "open"}}),
                &[],
            ),
            Self::GhPrView => (
                "Read a pull request's status, checks, review decision, and description. Defaults to the PR for the current branch.",
                json!({"number": {"type": "integer", "minimum": 1}}),
                &[],
            ),
            Self::GhPrCreate => (
                "Open a pull request for the current branch, which must already be pushed. Read the committed changes first (git_compare) to write the title and body.",
                json!({
                    "title": {"type": "string"},
                    "body": {"type": "string", "description": "Markdown description: what changed and why, and how it was tested."},
                    "base": {"type": "string", "description": "Target branch. Defaults to the repository's default branch."},
                    "draft": {"type": "boolean", "default": false}
                }),
                &["title", "body"],
            ),
        };
        ToolDefinition::function(
            self.name(),
            description,
            json!({
                "type": "object",
                "properties": properties,
                "required": required,
                "additionalProperties": false
            }),
        )
    }
}

fn parse<T: DeserializeOwned>(name: &str, arguments: &str) -> Result<T> {
    let arguments = arguments.trim();
    let arguments = if arguments.is_empty() || arguments == "null" {
        "{}"
    } else {
        arguments
    };
    serde_json::from_str(arguments).map_err(|error| {
        anyhow!("Invalid arguments for {name}: {error}. Check the tool schema and try again.")
    })
}

#[derive(Deserialize)]
struct EmptyArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LogArgs {
    count: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiffArgs {
    scope: Diff,
    #[serde(default)]
    format: DiffFormat,
    path: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShowArgs {
    revision: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompareArgs {
    base: String,
    head: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PathArgs {
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PathsArgs {
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    all: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CommitArgs {
    subject: String,
    body: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BranchArgs {
    name: String,
    start: Option<String>,
    switch: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SwitchArgs {
    branch: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StashArgs {
    message: Option<String>,
    #[serde(default)]
    include_untracked: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemoteArgs {
    remote: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PushArgs {
    remote: Option<String>,
    branch: Option<String>,
    set_upstream: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetRemoteArgs {
    name: Option<String>,
    url: String,
    #[serde(default)]
    replace: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RepoCreateArgs {
    name: Option<String>,
    visibility: Option<String>,
    description: Option<String>,
    remote: Option<String>,
    push: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrListArgs {
    state: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrViewArgs {
    number: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrCreateArgs {
    title: String,
    body: Option<String>,
    base: Option<String>,
    #[serde(default)]
    draft: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RepoEditArgs {
    visibility: Option<String>,
    description: Option<String>,
    homepage: Option<String>,
    default_branch: Option<String>,
    #[serde(default)]
    add_topics: Vec<String>,
    #[serde(default)]
    remove_topics: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReleaseViewArgs {
    tag: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReleaseCreateArgs {
    tag: String,
    title: Option<String>,
    notes: Option<String>,
    #[serde(default)]
    generate_notes: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    target: Option<String>,
    #[serde(default)]
    assets: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReleaseUploadArgs {
    tag: String,
    assets: Vec<String>,
}
