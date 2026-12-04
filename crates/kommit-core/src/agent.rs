//! The tool-calling loop: the model inspects the repository and commits through
//! the bot's Git tools until it has nothing left to do.

use std::borrow::Cow;

use anyhow::{Result, bail};

use crate::model::{Message, Model};
use crate::tools::BotTools;

/// Upper bound on model turns in one run. Splitting a large change into
/// several commits takes a status check plus a stage and commit per group,
/// so this leaves room for real work while still stopping a runaway loop.
const MAX_TOOL_ROUNDS: usize = 24;
/// Stop when the model repeats the exact same failing call this many times.
const MAX_REPEATED_FAILURES: usize = 2;
const SUMMARY_LIMIT: usize = 400;

/// What the loop reports while it works.
pub trait Observer {
    fn tool(&mut self, name: &str, summary: &str);
    fn tool_succeeded(&mut self, name: &str, output: &str);
    fn tool_failed(&mut self, name: &str, error: &str);
}

/// Runs the loop and returns the model's final report.
pub fn run(
    model: &Model,
    system: &str,
    mut messages: Vec<Message<'_>>,
    tools: &BotTools<'_>,
    observer: &mut impl Observer,
) -> Result<String> {
    let definitions = tools.definitions();
    let mut report = String::new();
    let mut last_failure: Option<(String, usize)> = None;
    for round in 0..MAX_TOOL_ROUNDS {
        let completion = match model.complete(system, &messages, &definitions, |_| Ok(())) {
            Err(error)
                if round == 0
                    && matches!(
                        error.downcast_ref::<ureq::Error>(),
                        Some(ureq::Error::StatusCode(400 | 422))
                    ) =>
            {
                bail!(
                    "The provider rejected the request with tools. Bots need a model that supports tool calling."
                )
            }
            result => result?,
        };
        if completion.calls.is_empty() {
            report.push_str(&completion.text);
            return Ok(report);
        }

        let mut results = Vec::with_capacity(completion.calls.len());
        for call in &completion.calls {
            let name = call.function.name.as_str();
            observer.tool(name, &summarize(&call.function.arguments));
            let content = match tools.run(name, &call.function.arguments) {
                Ok(output) => {
                    observer.tool_succeeded(name, &output);
                    last_failure = None;
                    if output.trim().is_empty() {
                        "Done. No output.".to_owned()
                    } else {
                        output
                    }
                }
                Err(error) => {
                    let error = format!("{error:#}");
                    observer.tool_failed(name, &error);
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
        if last_failure
            .as_ref()
            .is_some_and(|(_, count)| *count >= MAX_REPEATED_FAILURES)
        {
            break;
        }
    }

    // Out of rounds or stuck: ask for a final report without tools.
    report.push_str(&model.answer(system, &messages, |_| Ok(()))?);
    Ok(report)
}

/// A short, single-line view of tool arguments for the event log.
pub fn summarize(arguments: &str) -> String {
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Observer, run, summarize};
    use crate::git::Repository;
    use crate::model::Message;
    use crate::testing::{MockProvider, TempRepo, text_reply, tool_reply};
    use crate::tools::BotTools;

    #[derive(Default)]
    struct Recorder {
        tools: Vec<String>,
        failures: Vec<String>,
    }

    impl Observer for Recorder {
        fn tool(&mut self, name: &str, _: &str) {
            self.tools.push(name.into());
        }
        fn tool_succeeded(&mut self, _: &str, _: &str) {}
        fn tool_failed(&mut self, _: &str, error: &str) {
            self.failures.push(error.into());
        }
    }

    fn start(repo: &TempRepo, replies: Vec<serde_json::Value>) -> (String, Recorder, MockProvider) {
        let provider = MockProvider::start(replies);
        let repository = Repository::discover(repo.root()).unwrap();
        let tools = BotTools::new(&repository);
        let mut recorder = Recorder::default();
        let report = run(
            &provider.model(),
            "system",
            vec![Message::User { content: "commit" }],
            &tools,
            &mut recorder,
        )
        .unwrap();
        (report, recorder, provider)
    }

    #[test]
    fn stages_and_commits_then_reports() {
        let repo = TempRepo::new();
        repo.write("notes.txt", "hello\n");
        let (report, recorder, provider) = start(
            &repo,
            vec![
                tool_reply(&[("git_status", json!({}))]),
                tool_reply(&[("git_stage", json!({"paths": ["notes.txt"]}))]),
                tool_reply(&[("git_commit", json!({"subject": "Add notes"}))]),
                text_reply("abc1234 Add notes"),
            ],
        );
        assert_eq!(repo.git(&["log", "-1", "--format=%s"]).trim(), "Add notes");
        assert_eq!(recorder.tools, ["git_status", "git_stage", "git_commit"]);
        assert_eq!(report, "abc1234 Add notes");
        let requests = provider.requests.lock().unwrap();
        let last = requests[3]["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(last["role"], "tool");
        assert!(last["content"].as_str().unwrap().contains("Add notes"));
    }

    #[test]
    fn repeated_failures_stop_the_loop() {
        let repo = TempRepo::new();
        let bad = || tool_reply(&[("git_commit", json!({"subject": "Nothing"}))]);
        let (report, recorder, provider) =
            start(&repo, vec![bad(), bad(), text_reply("Nothing was staged.")]);
        assert_eq!(recorder.failures.len(), 2);
        assert!(recorder.failures[0].contains("Nothing is staged"));
        let requests = provider.requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(requests[2].get("tools").is_none());
        assert_eq!(report, "Nothing was staged.");
    }

    #[test]
    fn summarizes_arguments_on_one_line() {
        assert_eq!(summarize("{}"), "");
        assert_eq!(
            summarize(r#"{"paths":["src/a.rs","b c.txt"],"all":false}"#),
            "all=false  paths=[src/a.rs, b c.txt]"
        );
        assert_eq!(
            summarize(r#"{"subject":"Fix it","body":"line one\nline two"}"#),
            "body=line one line two  subject=Fix it"
        );
        assert!(summarize(&format!(r#"{{"subject":"{}"}}"#, "x".repeat(500))).ends_with('…'));
    }
}
