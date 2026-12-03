pub mod prompt;

use std::borrow::Cow;

use anyhow::Result;

use crate::model::{Message, Model};
use crate::tools::GitTools;
use prompt::PromptTask;

const MAX_TOOL_ROUNDS: usize = 3;

pub enum Event<'a> {
    Text(&'a str),
    Tool(&'a str),
    ToolsUnavailable,
}

pub fn reply(
    model: &Model,
    mut messages: Vec<Message<'_>>,
    tools: Option<&GitTools<'_>>,
    mut emit: impl FnMut(Event<'_>) -> Result<()>,
) -> Result<String> {
    let Some(tools) = tools else {
        return model.answer(PromptTask::Chat, &messages, |text| emit(Event::Text(text)));
    };
    let definitions = tools.definitions();
    if definitions.is_empty() {
        return model.answer(PromptTask::Chat, &messages, |text| emit(Event::Text(text)));
    }

    for round in 0..MAX_TOOL_ROUNDS {
        let completion = match model.complete(PromptTask::Chat, &messages, &definitions, |text| {
            emit(Event::Text(text))
        }) {
            Err(error)
                if round == 0
                    && matches!(
                        error.downcast_ref::<ureq::Error>(),
                        Some(ureq::Error::StatusCode(400 | 422))
                    ) =>
            {
                emit(Event::ToolsUnavailable)?;
                return model.answer(PromptTask::Chat, &messages, |text| emit(Event::Text(text)));
            }
            result => result?,
        };
        if completion.calls.is_empty() {
            return Ok(completion.text);
        }
        let mut results = Vec::with_capacity(completion.calls.len());
        for call in &completion.calls {
            emit(Event::Tool(&call.function.name))?;
            let content = match tools.run(&call.function.name, &call.function.arguments) {
                Ok(output) if output.trim().is_empty() => "No results.".into(),
                Ok(output) => output,
                Err(error) => format!("Git tool error. {error:#}"),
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
    }

    model.answer(PromptTask::Chat, &messages, |text| emit(Event::Text(text)))
}
