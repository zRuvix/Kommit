mod message;
mod response;

use std::io::{BufReader, Read};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use ureq::http::{HeaderValue, Uri};

use crate::chat::prompt::PromptTask;
use crate::config::{Settings, env_value};
use crate::tools::ToolDefinition;

pub use message::Message;
use response::{Completion, read_json, read_stream};

const DEFAULT_API: &str = "https://api.openai.com/v1";
const WIRE_LIMIT: usize = 2 * 1024 * 1024;
/// Attempts per request when the provider is briefly unavailable.
const ATTEMPTS: u32 = 3;

pub struct Model {
    pub name: String,
    endpoint: Uri,
    authorization: Option<(HeaderValue, ApiKeySource)>,
    loopback: bool,
    agent: ureq::Agent,
}

enum ApiKeySource {
    Environment,
    Config,
}

#[derive(Serialize)]
struct Request<'a> {
    model: &'a str,
    stream: bool,
    messages: &'a [&'a Message<'a>],
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<&'a [ToolDefinition]>,
}

impl Model {
    pub fn from_settings(settings: Settings) -> Result<Self> {
        let name = settings
            .model
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .context("Set model in config.toml or set KOMMIT_MODEL.")?
            .to_owned();
        let authorization = env_value("KOMMIT_API_KEY")
            .map(|key| (key, ApiKeySource::Environment))
            .or_else(|| settings.api_key.map(|key| (key, ApiKeySource::Config)))
            .filter(|(key, _)| !key.trim().is_empty())
            .map(|(key, source)| -> Result<_> {
                let mut header = HeaderValue::from_str(&format!("Bearer {}", key.trim()))
                    .context("The API key contains invalid header characters.")?;
                header.set_sensitive(true);
                Ok((header, source))
            })
            .transpose()?;
        let base_url = settings.base_url.as_deref().unwrap_or(DEFAULT_API).trim();
        let endpoint: Uri = format!("{}/chat/completions", base_url.trim_end_matches('/'))
            .parse()
            .context("Set base_url or KOMMIT_BASE_URL to a valid API base URL.")?;
        let loopback = matches!(endpoint.host(), Some("localhost" | "127.0.0.1" | "[::1]"));
        ensure!(
            endpoint
                .authority()
                .is_some_and(|value| !value.as_str().contains('@'))
                && endpoint.query().is_none()
                && !base_url.contains('#')
                && (endpoint.scheme_str() == Some("https")
                    || (loopback && endpoint.scheme_str() == Some("http"))),
            "Use an HTTPS API base URL such as {DEFAULT_API}, or HTTP on loopback."
        );
        let mut config = ureq::Agent::config_builder()
            .max_redirects(0)
            // Reasoning models can think for a while before the first token.
            .timeout_global(Some(Duration::from_secs(600)))
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_per_read(Some(Duration::from_secs(180)));
        if loopback {
            config = config.proxy(None);
        }
        Ok(Self {
            name,
            endpoint,
            authorization,
            loopback,
            agent: config.build().into(),
        })
    }

    pub fn endpoint(&self) -> &Uri {
        &self.endpoint
    }

    pub fn api_key_status(&self) -> &'static str {
        match &self.authorization {
            Some((_, ApiKeySource::Environment)) => "set via KOMMIT_API_KEY",
            Some((_, ApiKeySource::Config)) => "set in config.toml",
            None if self.loopback => "optional for loopback",
            None => "missing (set api_key or KOMMIT_API_KEY)",
        }
    }

    pub fn answer(
        &self,
        task: PromptTask,
        messages: &[Message<'_>],
        can_write: bool,
        on_text: impl FnMut(&str) -> Result<()>,
    ) -> Result<String> {
        let reply = self.complete(task, messages, &[], can_write, on_text)?;
        ensure!(
            reply.calls.is_empty(),
            "The model requested a tool when tools were disabled."
        );
        Ok(reply.text)
    }

    pub fn complete(
        &self,
        task: PromptTask,
        messages: &[Message<'_>],
        tools: &[ToolDefinition],
        can_write: bool,
        mut on_text: impl FnMut(&str) -> Result<()>,
    ) -> Result<Completion> {
        ensure!(
            self.authorization.is_some() || self.loopback,
            "Set api_key in config.toml or set KOMMIT_API_KEY to connect to the provider."
        );
        let system = task.system_prompt(!tools.is_empty(), can_write);
        let system_message = Message::System { content: &system };
        let mut request_messages = Vec::with_capacity(messages.len() + 1);
        request_messages.push(&system_message);
        request_messages.extend(messages);

        let body = Request {
            model: &self.name,
            stream: true,
            messages: &request_messages,
            tools: (!tools.is_empty()).then_some(tools),
        };
        let mut attempt = 1;
        let mut response = loop {
            let mut request = self
                .agent
                .post(self.endpoint.clone())
                .header("Accept", "text/event-stream, application/json");
            if let Some((header, _)) = &self.authorization {
                request = request.header("Authorization", header.clone());
            }
            match request.send_json(&body) {
                Ok(response) => break response,
                Err(error) if attempt < ATTEMPTS && transient(&error) => {
                    // Nothing has streamed yet, so a retry cannot duplicate output.
                    thread::sleep(Duration::from_millis(750 * 2u64.pow(attempt)));
                    attempt += 1;
                }
                Err(ureq::Error::StatusCode(401 | 403)) => {
                    bail!("The provider rejected access. Check your API key and model permissions.")
                }
                Err(ureq::Error::StatusCode(404)) => bail!(
                    "The provider returned 404. Check base_url and that model {} exists.",
                    self.name
                ),
                Err(ureq::Error::StatusCode(429)) => {
                    bail!("The provider is rate-limiting requests or your quota has been reached.")
                }
                Err(error) => return Err(error).context("The model request failed"),
            }
        };
        let json = response
            .headers()
            .get("content-type")
            .and_then(|header| header.to_str().ok())
            .is_some_and(|header| header.starts_with("application/json"));
        let wire = response.body_mut().as_reader().take(WIRE_LIMIT as u64 + 1);
        if json {
            read_json(wire, &mut on_text)
        } else {
            read_stream(BufReader::new(wire), &mut on_text)
        }
    }
}

fn transient(error: &ureq::Error) -> bool {
    matches!(
        error,
        ureq::Error::StatusCode(408 | 409 | 425 | 500 | 502 | 503 | 504 | 520..=529)
            | ureq::Error::Timeout(_)
            | ureq::Error::ConnectionFailed
            | ureq::Error::Io(_)
    )
}
