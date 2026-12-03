use anyhow::{Context, Result, ensure};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::config::ChatContext;
use crate::git::{Diff, Repository};

use super::ToolDefinition;

const OUTPUT_LIMIT: usize = 8 * 1024;
const MAX_COMMITS: usize = 50;

pub struct GitTools<'a> {
    repo: &'a Repository,
    context: ChatContext,
}

#[derive(Clone, Copy)]
enum GitTool {
    Status,
    Log,
    Branches,
    Diff,
    ShowCommit,
    Compare,
}

const TOOLS: [GitTool; 6] = [
    GitTool::Status,
    GitTool::Log,
    GitTool::Branches,
    GitTool::Diff,
    GitTool::ShowCommit,
    GitTool::Compare,
];

impl<'a> GitTools<'a> {
    pub fn new(repo: &'a Repository, context: ChatContext) -> Self {
        Self { repo, context }
    }

    pub fn definitions(&self) -> Vec<ToolDefinition> {
        TOOLS
            .into_iter()
            .filter(|tool| tool.available(self.context))
            .map(|tool| tool.definition(self.context))
            .collect()
    }

    pub fn run(&self, name: &str, arguments: &str) -> Result<String> {
        let tool = TOOLS
            .into_iter()
            .find(|tool| tool.name() == name)
            .context("GitBot does not recognize this tool.")?;
        ensure!(
            tool.available(self.context),
            "This tool is disabled in the current context."
        );
        match tool {
            GitTool::Status => {
                parse::<EmptyArgs>(arguments)?;
                self.repo.status(OUTPUT_LIMIT)
            }
            GitTool::Log => {
                let args: LogArgs = parse(arguments)?;
                let count = args.count.unwrap_or(8);
                ensure!(
                    (1..=MAX_COMMITS).contains(&count),
                    "Commit count must be between 1 and {MAX_COMMITS}."
                );
                self.repo.log(count, OUTPUT_LIMIT)
            }
            GitTool::Branches => {
                parse::<EmptyArgs>(arguments)?;
                self.repo.branches(OUTPUT_LIMIT)
            }
            GitTool::Diff => {
                let args: DiffArgs = parse(arguments)?;
                ensure!(
                    matches!(
                        (self.context, args.scope),
                        (ChatContext::Repo, _)
                            | (ChatContext::Staged, Diff::Staged)
                            | (ChatContext::Working, Diff::Working)
                    ),
                    "This diff is disabled in the current context."
                );
                self.repo.diff(args.scope, OUTPUT_LIMIT)
            }
            GitTool::ShowCommit => {
                let args: ShowArgs = parse(arguments)?;
                self.repo.show_commit(&args.revision, OUTPUT_LIMIT)
            }
            GitTool::Compare => {
                let args: CompareArgs = parse(arguments)?;
                self.repo.compare(&args.base, &args.head, OUTPUT_LIMIT)
            }
        }
    }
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
        }
    }

    fn available(self, context: ChatContext) -> bool {
        match self {
            Self::Status | Self::Log | Self::Branches => context != ChatContext::Off,
            Self::Diff => matches!(
                context,
                ChatContext::Staged | ChatContext::Working | ChatContext::Repo
            ),
            Self::ShowCommit | Self::Compare => context == ChatContext::Repo,
        }
    }

    fn definition(self, context: ChatContext) -> ToolDefinition {
        let (description, properties, required): (&str, Value, &[&str]) = match self {
            Self::Status => ("Read branch status and changed paths.", json!({}), &[]),
            Self::Log => (
                "Read recent commit subjects from the current branch. Defaults to eight commits.",
                json!({"count": {"type": "integer", "minimum": 1, "maximum": MAX_COMMITS}}),
                &[],
            ),
            Self::Branches => ("List local and remote-tracking branches.", json!({}), &[]),
            Self::Diff => {
                let scopes: &[&str] = match context {
                    ChatContext::Staged => &["staged"],
                    ChatContext::Working => &["working"],
                    _ => &["staged", "working"],
                };
                (
                    "Read staged changes or unstaged changes to tracked files.",
                    json!({"scope": {"type": "string", "enum": scopes}}),
                    &["scope"],
                )
            }
            Self::ShowCommit => (
                "Read a commit's details and patch by ref or commit ID.",
                json!({"revision": {"type": "string"}}),
                &["revision"],
            ),
            Self::Compare => (
                "Read committed changes on the head branch since its merge base with the base branch.",
                json!({"base": {"type": "string"}, "head": {"type": "string"}}),
                &["base", "head"],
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

fn parse<T: DeserializeOwned>(arguments: &str) -> Result<T> {
    let arguments = if arguments.is_empty() {
        "{}"
    } else {
        arguments
    };
    serde_json::from_str(arguments)
        .map_err(|_| anyhow::anyhow!("Invalid arguments for this Git tool."))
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
