//! The Git tools a bot's model may call: inspect, stage, and commit, plus an
//! opt-in tool that adds a CHANGELOG.md entry. Document writing gets only the
//! read-only tools.
//!
//! Nothing here discards work, switches branches, or reaches the network:
//! pushing is done by the run itself after the model has committed.

use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::git::{Diff, DiffFormat, Repository};

const OUTPUT_LIMIT: usize = 12 * 1024;
const MAX_COMMITS: usize = 50;

#[derive(Serialize)]
pub struct ToolDefinition {
    #[serde(rename = "type")]
    kind: &'static str,
    pub function: FunctionDefinition,
}

#[derive(Serialize)]
pub struct FunctionDefinition {
    pub name: &'static str,
    pub description: &'static str,
    parameters: Value,
}

pub struct BotTools<'a> {
    repo: &'a Repository,
    tools: Vec<Tool>,
}

/// Which tools a model gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Inspect, stage, and commit; with `changelog`, also add CHANGELOG.md entries.
    Commit { changelog: bool },
    /// Inspect only.
    ReadOnly,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Status,
    Log,
    Branches,
    Diff,
    ShowCommit,
    ReadFile,
    ListFiles,
    Remotes,
    Stage,
    Unstage,
    Commit,
    Changelog,
}

const READ_TOOLS: [Tool; 8] = [
    Tool::Status,
    Tool::Log,
    Tool::Branches,
    Tool::Diff,
    Tool::ShowCommit,
    Tool::ReadFile,
    Tool::ListFiles,
    Tool::Remotes,
];

const WRITE_TOOLS: [Tool; 3] = [Tool::Stage, Tool::Unstage, Tool::Commit];

impl<'a> BotTools<'a> {
    /// The commit tools, without changelog entries.
    #[cfg(test)]
    pub fn new(repo: &'a Repository) -> Self {
        Self::with(repo, Access::Commit { changelog: false })
    }

    pub fn with(repo: &'a Repository, access: Access) -> Self {
        let mut tools = READ_TOOLS.to_vec();
        if let Access::Commit { changelog } = access {
            tools.extend(WRITE_TOOLS);
            if changelog {
                tools.push(Tool::Changelog);
            }
        }
        Self { repo, tools }
    }

    pub fn definitions(&self) -> Vec<ToolDefinition> {
        self.tools.iter().copied().map(Tool::definition).collect()
    }

    pub fn run(&self, name: &str, arguments: &str) -> Result<String> {
        let tool = self
            .tools
            .iter()
            .copied()
            .find(|tool| tool.name() == name)
            .with_context(|| {
                format!(
                    "Unknown tool {name}. Available tools: {}.",
                    self.tools
                        .iter()
                        .map(|tool| tool.name())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?;
        let repo = self.repo;
        match tool {
            Tool::Status => {
                parse::<EmptyArgs>(name, arguments)?;
                repo.state(OUTPUT_LIMIT)
            }
            Tool::Log => {
                let args: LogArgs = parse(name, arguments)?;
                let count = args.count.unwrap_or(10);
                ensure!(
                    (1..=MAX_COMMITS).contains(&count),
                    "Commit count must be between 1 and {MAX_COMMITS}."
                );
                repo.log(count, OUTPUT_LIMIT)
            }
            Tool::Branches => {
                parse::<EmptyArgs>(name, arguments)?;
                repo.branches(OUTPUT_LIMIT)
            }
            Tool::Diff => {
                let args: DiffArgs = parse(name, arguments)?;
                repo.scoped_diff(args.scope, args.format, args.path.as_deref(), OUTPUT_LIMIT)
            }
            Tool::ShowCommit => {
                let args: ShowArgs = parse(name, arguments)?;
                repo.show_commit(&args.revision, OUTPUT_LIMIT)
            }
            Tool::ReadFile => {
                let args: PathArgs = parse(name, arguments)?;
                repo.read_file(&args.path, OUTPUT_LIMIT)
            }
            Tool::ListFiles => {
                let args: ListArgs = parse(name, arguments)?;
                repo.list_files(args.path.as_deref(), OUTPUT_LIMIT)
            }
            Tool::Remotes => {
                parse::<EmptyArgs>(name, arguments)?;
                repo.remotes()
            }
            Tool::Stage => {
                let args: PathsArgs = parse(name, arguments)?;
                repo.stage(&args.paths, args.all)
            }
            Tool::Unstage => {
                let args: PathsArgs = parse(name, arguments)?;
                repo.unstage(&args.paths, args.all)
            }
            Tool::Commit => {
                let args: CommitArgs = parse(name, arguments)?;
                repo.commit_staged(&args.subject, args.body.as_deref())
            }
            Tool::Changelog => {
                let args: ChangelogArgs = parse(name, arguments)?;
                crate::changelog::record(repo, &args.section, &args.entry)
            }
        }
    }
}

impl Tool {
    fn name(self) -> &'static str {
        match self {
            Self::Status => "git_status",
            Self::Log => "git_log",
            Self::Branches => "git_branches",
            Self::Diff => "git_diff",
            Self::ShowCommit => "git_show_commit",
            Self::ReadFile => "read_file",
            Self::ListFiles => "list_files",
            Self::Remotes => "git_remotes",
            Self::Stage => "git_stage",
            Self::Unstage => "git_unstage",
            Self::Commit => "git_commit",
            Self::Changelog => "changelog_add",
        }
    }

    fn definition(self) -> ToolDefinition {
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
            Self::Diff => (
                "Read the patch or a per-file summary of staged changes or of unstaged changes to tracked files. Untracked files are not included; use read_file for those.",
                json!({
                    "scope": {"type": "string", "enum": ["staged", "working"]},
                    "format": {"type": "string", "enum": ["patch", "summary"], "default": "patch"},
                    "path": {"type": "string", "description": "Optional path relative to the repository root."}
                }),
                &["scope"],
            ),
            Self::ShowCommit => (
                "Read a commit's message and patch by ref or commit ID.",
                json!({"revision": {"type": "string"}}),
                &["revision"],
            ),
            Self::ReadFile => (
                "Read a file from the working tree, for example an untracked file before staging it.",
                json!({"path": {"type": "string", "description": "Path relative to the repository root."}}),
                &["path"],
            ),
            Self::ListFiles => (
                "List files in the working tree that Git tracks or would track (ignored files are left out), optionally under one folder.",
                json!({"path": {"type": "string", "description": "Optional folder relative to the repository root."}}),
                &[],
            ),
            Self::Remotes => (
                "List the repository's remotes and their URLs.",
                json!({}),
                &[],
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
            Self::Changelog => (
                "Add one entry under [Unreleased] in CHANGELOG.md (created if missing) and stage the file, so it lands in the next git_commit. Call it after staging a user-facing change and before committing it.",
                json!({
                    "section": {"type": "string", "enum": crate::changelog::SECTIONS},
                    "entry": {"type": "string", "description": "One short line for users, such as 'Export reports as CSV.'"}
                }),
                &["section", "entry"],
            ),
        };
        ToolDefinition {
            kind: "function",
            function: FunctionDefinition {
                name: self.name(),
                description,
                parameters: json!({
                    "type": "object",
                    "properties": properties,
                    "required": required,
                    "additionalProperties": false
                }),
            },
        }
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
#[serde(deny_unknown_fields)]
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
struct PathArgs {
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    path: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangelogArgs {
    section: String,
    entry: String,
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

#[cfg(test)]
mod tests {
    use super::{Access, BotTools};
    use crate::git::Repository;
    use crate::testing::TempRepo;

    fn names(tools: &BotTools<'_>) -> Vec<&'static str> {
        tools
            .definitions()
            .iter()
            .map(|definition| definition.function.name)
            .collect()
    }

    #[test]
    fn offers_only_inspect_stage_and_commit() {
        let fixture = TempRepo::new();
        let repo = Repository::discover(fixture.root()).unwrap();
        let tools = BotTools::new(&repo);
        let names = names(&tools);
        assert!(names.contains(&"git_commit") && names.contains(&"read_file"));
        for gone in [
            "git_push",
            "git_switch",
            "git_stash",
            "git_pull",
            "gh_repo_create",
        ] {
            assert!(!names.contains(&gone), "{gone} offered");
            assert!(tools.run(gone, "{}").is_err());
        }
        assert!(!names.contains(&"changelog_add"), "changelog is opt-in");
    }

    #[test]
    fn read_only_tools_cannot_change_the_repository() {
        let fixture = TempRepo::new();
        fixture.write("a.txt", "a\n");
        let repo = Repository::discover(fixture.root()).unwrap();
        let tools = BotTools::with(&repo, Access::ReadOnly);
        let names = names(&tools);
        assert!(names.contains(&"list_files") && names.contains(&"read_file"));
        for gone in ["git_stage", "git_unstage", "git_commit", "changelog_add"] {
            assert!(!names.contains(&gone), "{gone} offered");
        }
        assert!(tools.run("list_files", "{}").unwrap().contains("a.txt"));
    }

    #[test]
    fn changelog_tool_stages_an_entry() {
        let fixture = TempRepo::new();
        let repo = Repository::discover(fixture.root()).unwrap();
        let tools = BotTools::with(&repo, Access::Commit { changelog: true });
        assert!(names(&tools).contains(&"changelog_add"));
        tools
            .run(
                "changelog_add",
                r#"{"section":"Added","entry":"Search by tag."}"#,
            )
            .unwrap();
        assert!(
            fixture
                .git(&["diff", "--cached", "--name-only"])
                .contains("CHANGELOG.md")
        );
        assert!(
            tools
                .run("changelog_add", r#"{"section":"Misc","entry":"x"}"#)
                .is_err()
        );
    }
}
