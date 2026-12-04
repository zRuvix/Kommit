pub mod prompt;

use std::borrow::Cow;

use anyhow::Result;

use crate::model::{Message, Model};
use crate::tools::{Gate, GitTools};
use prompt::PromptTask;

/// Upper bound on model turns in one reply. Splitting a large change into
/// several commits takes a status check plus a stage and commit per group,
/// so this leaves room for real work while still stopping a runaway loop.
const MAX_TOOL_ROUNDS: usize = 24;
/// Stop when the model repeats the exact same failing call this many times.
const MAX_REPEATED_FAILURES: usize = 2;
const SUMMARY_LIMIT: usize = 160;

/// What the agent loop needs from the interface that hosts it.
pub trait Host {
    fn text(&mut self, text: &str) -> Result<()>;
    fn tool(&mut self, name: &str, summary: &str) -> Result<()>;
    fn tool_failed(&mut self, error: &str) -> Result<()>;
    fn tools_unavailable(&mut self) -> Result<()>;
    /// Asks the user whether a change may run. `false` declines it.
    fn approve(&mut self, name: &str, summary: &str) -> Result<bool>;
}

pub struct Reply {
    pub text: String,
    /// One line per tool call, kept so later turns know what already happened.
    pub actions: Vec<String>,
}

pub fn reply(
    model: &Model,
    task: PromptTask,
    mut messages: Vec<Message<'_>>,
    tools: Option<&GitTools<'_>>,
    host: &mut impl Host,
) -> Result<Reply> {
    let plain = |host: &mut dyn Host, messages: &[Message<'_>]| -> Result<Reply> {
        let text = model.answer(task, messages, false, |text| host.text(text))?;
        Ok(Reply {
            text,
            actions: Vec::new(),
        })
    };
    let Some(tools) = tools else {
        return plain(host, &messages);
    };
    let definitions = tools.definitions();
    if definitions.is_empty() {
        return plain(host, &messages);
    }
    let can_write = tools.can_write();

    let mut actions = Vec::new();
    let mut transcript = String::new();
    let mut last_failure: Option<(String, usize)> = None;
    for round in 0..MAX_TOOL_ROUNDS {
        let completion = match model.complete(task, &messages, &definitions, can_write, |text| {
            host.text(text)
        }) {
            Err(error)
                if round == 0
                    && matches!(
                        error.downcast_ref::<ureq::Error>(),
                        Some(ureq::Error::StatusCode(400 | 422))
                    ) =>
            {
                host.tools_unavailable()?;
                return plain(host, &messages);
            }
            result => result?,
        };
        transcript.push_str(&completion.text);
        if completion.calls.is_empty() {
            return Ok(Reply {
                text: transcript,
                actions,
            });
        }
        if !completion.text.trim().is_empty() && !completion.text.ends_with('\n') {
            transcript.push('\n');
            host.text("\n")?;
        }

        let mut results = Vec::with_capacity(completion.calls.len());
        let mut stop = false;
        for call in &completion.calls {
            let name = call.function.name.as_str();
            let summary = summarize(&call.function.arguments);
            host.tool(name, &summary)?;
            let outcome = if stop {
                Err("Skipped because an earlier call in this batch was declined.".to_owned())
            } else {
                match tools.gate(name) {
                    Gate::Confirm if !host.approve(name, &summary)? => {
                        stop = true;
                        Err(concat!(
                            "The user declined this action. Do not retry it or work around it. ",
                            "Tell the user what you did and give the command they can run themselves."
                        )
                        .to_owned())
                    }
                    _ => tools
                        .run(name, &call.function.arguments)
                        .map_err(|error| format!("{error:#}")),
                }
            };
            let content = match outcome {
                Ok(output) => {
                    actions.push(format!("{name} {summary} -> ok"));
                    last_failure = None;
                    if output.trim().is_empty() {
                        "Done. No output.".to_owned()
                    } else {
                        output
                    }
                }
                Err(error) => {
                    host.tool_failed(&error)?;
                    actions.push(format!(
                        "{name} {summary} -> failed: {}",
                        first_line(&error)
                    ));
                    let key = format!("{name}{}", call.function.arguments);
                    let count = match &last_failure {
                        Some((last, count)) if *last == key => count + 1,
                        _ => 1,
                    };
                    last_failure = Some((key, count));
                    format!("Error: {error}")
                }
            };
            results.push(Message::Tool {
                tool_call_id: call.id.clone(),
                content,
            });
        }
        messages.push(Message::Assistant {
            content: (!completion.text.trim().is_empty()).then_some(Cow::Owned(completion.text)),
            tool_calls: completion.calls,
        });
        messages.extend(results);
        if stop
            || last_failure
                .as_ref()
                .is_some_and(|(_, count)| *count >= MAX_REPEATED_FAILURES)
        {
            break;
        }
    }

    // Out of rounds, declined, or stuck: ask for a final summary without tools.
    let text = model.answer(task, &messages, can_write, |text| host.text(text))?;
    transcript.push_str(&text);
    Ok(Reply {
        text: transcript,
        actions,
    })
}

/// A short, single-line view of tool arguments for the terminal and history.
fn summarize(arguments: &str) -> String {
    let compact = match serde_json::from_str::<serde_json::Value>(arguments) {
        Ok(serde_json::Value::Object(map)) if map.is_empty() => String::new(),
        Ok(serde_json::Value::Object(map)) => map
            .iter()
            .map(|(key, value)| match value {
                serde_json::Value::String(text) => format!("{key}={text}"),
                serde_json::Value::Array(items) => format!(
                    "{key}=[{}]",
                    items
                        .iter()
                        .map(|item| item
                            .as_str()
                            .map_or_else(|| item.to_string(), str::to_owned))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                other => format!("{key}={other}"),
            })
            .collect::<Vec<_>>()
            .join("  "),
        _ => arguments.trim().to_owned(),
    };
    let compact = compact.replace(['\n', '\r'], " ");
    if compact.chars().count() > SUMMARY_LIMIT {
        let cut: String = compact.chars().take(SUMMARY_LIMIT).collect();
        format!("{cut}…")
    } else {
        compact
    }
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use anyhow::Result;
    use serde_json::json;

    use super::{Host, PromptTask, reply, summarize};
    use crate::config::{Approval, ChatContext};
    use crate::git::Repository;
    use crate::model::Message;
    use crate::testing::{MockProvider, TempRepo, text_reply, tool_reply};
    use crate::tools::GitTools;

    #[derive(Default)]
    struct Recorder {
        text: String,
        tools: Vec<String>,
        approvals: Vec<String>,
        allow: bool,
    }

    impl Host for Recorder {
        fn text(&mut self, text: &str) -> Result<()> {
            self.text.push_str(text);
            Ok(())
        }
        fn tool(&mut self, name: &str, _: &str) -> Result<()> {
            self.tools.push(name.into());
            Ok(())
        }
        fn tool_failed(&mut self, _: &str) -> Result<()> {
            Ok(())
        }
        fn tools_unavailable(&mut self) -> Result<()> {
            Ok(())
        }
        fn approve(&mut self, name: &str, _: &str) -> Result<bool> {
            self.approvals.push(name.into());
            Ok(self.allow)
        }
    }

    fn run(
        repo: &TempRepo,
        approval: Approval,
        replies: Vec<serde_json::Value>,
        host: &mut Recorder,
    ) -> (super::Reply, MockProvider) {
        let provider = MockProvider::start(replies);
        let model = provider.model();
        let repository = Repository::discover(repo.root()).unwrap();
        let tools = GitTools::new(&repository, ChatContext::Status, approval);
        let result = reply(
            &model,
            PromptTask::Chat,
            vec![Message::User {
                content: "commit my changes",
            }],
            Some(&tools),
            host,
        )
        .unwrap();
        (result, provider)
    }

    #[test]
    fn agent_stages_and_commits_without_asking_in_auto_mode() {
        let repo = TempRepo::new();
        repo.write(
            "notes.txt",
            "hello
",
        );
        let mut host = Recorder::default();
        let (result, provider) = run(
            &repo,
            Approval::Auto,
            vec![
                tool_reply(&[("git_status", json!({}))]),
                tool_reply(&[("git_stage", json!({"paths": ["notes.txt"]}))]),
                tool_reply(&[("git_commit", json!({"subject": "Add notes"}))]),
                text_reply("Committed notes.txt as Add notes."),
            ],
            &mut host,
        );
        assert_eq!(repo.git(&["log", "-1", "--format=%s"]).trim(), "Add notes");
        assert_eq!(host.tools, ["git_status", "git_stage", "git_commit"]);
        assert!(host.approvals.is_empty());
        assert_eq!(result.actions.len(), 3);
        assert!(
            result
                .actions
                .iter()
                .all(|action| action.ends_with("-> ok"))
        );
        assert!(result.text.contains("Committed notes.txt"));

        let requests = provider.requests.lock().unwrap();
        assert_eq!(requests.len(), 4);
        let system = requests[0]["messages"][0]["content"].as_str().unwrap();
        assert!(system.contains("You are an agent"));
        let tools: Vec<&str> = requests[0]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["function"]["name"].as_str().unwrap())
            .collect();
        assert!(tools.contains(&"git_commit") && tools.contains(&"git_diff"));
        // The commit result reached the model.
        let last = requests[3]["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(last["role"], "tool");
        assert!(last["content"].as_str().unwrap().contains("Add notes"));
    }

    #[test]
    fn declined_action_stops_the_loop_and_changes_nothing() {
        let repo = TempRepo::new();
        repo.write(
            "a.txt", "a
",
        );
        let mut host = Recorder::default();
        let (result, provider) = run(
            &repo,
            Approval::Ask,
            vec![
                tool_reply(&[
                    ("git_stage", json!({"all": true})),
                    ("git_commit", json!({"subject": "Add a"})),
                ]),
                text_reply("You declined staging. Run git add a.txt yourself."),
            ],
            &mut host,
        );
        assert_eq!(host.approvals, ["git_stage"]);
        assert!(repo.git(&["status", "--porcelain"]).contains("?? a.txt"));
        assert_eq!(result.actions.len(), 2);
        assert!(
            result
                .actions
                .iter()
                .all(|action| action.contains("failed"))
        );
        let requests = provider.requests.lock().unwrap();
        // The follow-up request is the tool-free summary.
        assert!(requests[1].get("tools").is_none());
    }

    #[test]
    fn tool_errors_go_back_to_the_model_and_repeats_stop() {
        let repo = TempRepo::new();
        let mut host = Recorder::default();
        let bad = || tool_reply(&[("git_commit", json!({"subject": "Nothing"}))]);
        let (result, provider) = run(
            &repo,
            Approval::Auto,
            vec![bad(), bad(), text_reply("Nothing was staged.")],
            &mut host,
        );
        assert_eq!(result.actions.len(), 2);
        assert!(result.actions[0].contains("Nothing is staged"));
        let requests = provider.requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(requests[2].get("tools").is_none());
        assert!(result.text.ends_with("Nothing was staged."));
    }

    #[test]
    fn read_only_offers_no_write_tools() {
        let repo = TempRepo::new();
        let repository = Repository::discover(repo.root()).unwrap();
        let tools = GitTools::new(&repository, ChatContext::Status, Approval::ReadOnly);
        assert!(!tools.can_write());
        assert!(tools.run("git_stage", r#"{"all":true}"#).is_err());
    }

    #[test]
    fn summarizes_arguments_on_one_line() {
        assert_eq!(summarize("{}"), "");
        assert_eq!(summarize(""), "");
        assert_eq!(
            summarize(r#"{"paths":["src/a.rs","b c.txt"],"all":false}"#),
            "all=false  paths=[src/a.rs, b c.txt]"
        );
        assert_eq!(
            summarize(r#"{"subject":"Fix it","body":"line one\nline two"}"#),
            "body=line one line two  subject=Fix it"
        );
        assert!(summarize(&format!(r#"{{"subject":"{}"}}"#, "x".repeat(400))).ends_with('…'));
    }
}
