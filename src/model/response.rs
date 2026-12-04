use std::collections::BTreeMap;
use std::io::{BufRead, Read};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use super::message::ToolCall;

const REPLY_LIMIT: usize = 48 * 1024;
const EVENT_LIMIT: usize = 128 * 1024;
const MAX_TOOL_CALLS: usize = 16;
const REQUEST_FIELD_LIMIT: usize = 128;
const ARGUMENT_LIMIT: usize = 16 * 1024;

#[derive(Default)]
pub struct Completion {
    pub text: String,
    pub calls: Vec<ToolCall>,
}

#[derive(Deserialize)]
struct Reply {
    #[serde(default)]
    choices: Vec<Choice>,
    error: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Choice {
    delta: Option<Delta>,
    message: Option<Delta>,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct Delta {
    content: Option<String>,
    tool_calls: Option<Vec<ToolDelta>>,
}

#[derive(Deserialize)]
struct ToolDelta {
    index: Option<usize>,
    id: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    function: Option<FunctionDelta>,
}

#[derive(Deserialize)]
struct FunctionDelta {
    name: Option<String>,
    arguments: Option<String>,
}

#[derive(Default)]
struct ToolParts {
    id: String,
    name: String,
    arguments: String,
}

#[derive(Default)]
struct Accumulator {
    text: String,
    calls: BTreeMap<usize, ToolParts>,
    finished: bool,
    truncated: bool,
    incomplete_calls: bool,
}

pub(super) fn read_json(
    wire: impl Read,
    on_text: &mut impl FnMut(&str) -> Result<()>,
) -> Result<Completion> {
    let mut body = Vec::new();
    wire.take(EVENT_LIMIT as u64 + 1).read_to_end(&mut body)?;
    ensure!(
        body.len() <= EVENT_LIMIT,
        "The provider response was too large."
    );
    let mut response = Accumulator::default();
    response.accept(&body, on_text)?;
    response.finish()
}

pub(super) fn read_stream(
    mut wire: impl BufRead,
    on_text: &mut impl FnMut(&str) -> Result<()>,
) -> Result<Completion> {
    let mut line = Vec::new();
    let mut event = Vec::new();
    let mut response = Accumulator::default();
    loop {
        line.clear();
        let read = wire
            .by_ref()
            .take(EVENT_LIMIT as u64 + 1)
            .read_until(b'\n', &mut line)?;
        ensure!(read <= EVENT_LIMIT, "A model event was too large.");
        if read == 0 || matches!(line.as_slice(), b"\n" | b"\r\n") {
            if event == b"[DONE]\n" {
                return response.finish();
            }
            if !event.is_empty() {
                response.accept(&event, on_text)?;
                if response.truncated {
                    return response.finish();
                }
                event.clear();
            }
            if read == 0 {
                ensure!(
                    response.finished,
                    "The model stream closed before completing the reply."
                );
                return response.finish();
            }
        } else if let Some(data) = line.strip_prefix(b"data:") {
            let data = data.strip_prefix(b" ").unwrap_or(data);
            let data = data.strip_suffix(b"\n").unwrap_or(data);
            let data = data.strip_suffix(b"\r").unwrap_or(data);
            ensure!(
                event.len() + data.len() < EVENT_LIMIT,
                "A model event was too large."
            );
            event.extend_from_slice(data);
            event.push(b'\n');
        }
    }
}

impl Accumulator {
    fn accept(&mut self, bytes: &[u8], on_text: &mut impl FnMut(&str) -> Result<()>) -> Result<()> {
        let reply: Reply =
            serde_json::from_slice(bytes).context("Invalid JSON in the model reply")?;
        ensure!(
            reply.error.is_none(),
            "The provider reported an error during the reply."
        );
        let Some(choice) = reply.choices.into_iter().next() else {
            return Ok(());
        };
        self.finished |= choice.finish_reason.is_some();
        self.incomplete_calls |= matches!(
            choice.finish_reason.as_deref(),
            Some("length" | "content_filter")
        );
        let Some(delta) = choice.delta.or(choice.message) else {
            return Ok(());
        };
        if let Some(content) = delta.content {
            let remaining = REPLY_LIMIT - self.text.len();
            let part = &content[..content.floor_char_boundary(remaining.min(content.len()))];
            if !part.is_empty() {
                self.text.push_str(part);
                on_text(part)?;
            }
            if part.len() < content.len() {
                self.truncated = true;
                return on_text("\n[Reply truncated.]");
            }
        }
        for (position, call) in delta.tool_calls.unwrap_or_default().into_iter().enumerate() {
            let index = call.index.unwrap_or(position);
            ensure!(
                index < MAX_TOOL_CALLS,
                "The model requested too many tools in one reply."
            );
            self.calls.entry(index).or_default().append(call)?;
        }
        Ok(())
    }

    fn finish(self) -> Result<Completion> {
        let mut calls = Vec::new();
        if !self.truncated {
            ensure!(
                self.calls.is_empty() || !self.incomplete_calls,
                "The model returned incomplete tool calls."
            );
            for parts in self.calls.into_values() {
                let call = parts.finish()?;
                ensure!(
                    !calls.iter().any(|other: &ToolCall| other.id == call.id),
                    "The model repeated a tool call ID."
                );
                calls.push(call);
            }
        }
        ensure!(
            !self.text.trim().is_empty() || !calls.is_empty(),
            "The provider returned an empty reply."
        );
        Ok(Completion {
            text: self.text,
            calls,
        })
    }
}

impl ToolParts {
    fn append(&mut self, chunk: ToolDelta) -> Result<()> {
        ensure!(
            chunk.kind.is_none_or(|kind| kind == "function"),
            "Unsupported model tool type."
        );
        if let Some(id) = chunk.id.filter(|id| !id.is_empty()) {
            ensure!(
                id.len() <= REQUEST_FIELD_LIMIT && (self.id.is_empty() || self.id == id),
                "Invalid model tool call ID."
            );
            self.id = id;
        }
        if let Some(function) = chunk.function {
            if let Some(name) = function.name {
                ensure!(
                    self.name.len() + name.len() <= REQUEST_FIELD_LIMIT,
                    "The model tool name was too long."
                );
                self.name.push_str(&name);
            }
            if let Some(arguments) = function.arguments {
                ensure!(
                    self.arguments.len() + arguments.len() <= ARGUMENT_LIMIT,
                    "The model tool arguments were too large."
                );
                self.arguments.push_str(&arguments);
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<ToolCall> {
        ensure!(
            !self.id.is_empty() && self.id.bytes().all(|byte| byte.is_ascii_graphic()),
            "Invalid model tool call ID."
        );
        ensure!(
            !self.name.is_empty()
                && self
                    .name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')),
            "Invalid model tool name."
        );
        Ok(ToolCall::function(self.id, self.name, self.arguments))
    }
}
