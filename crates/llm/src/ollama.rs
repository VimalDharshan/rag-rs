use crate::wire::ndjson_lines;
use crate::{
    ChatRequest, Event, EventStream, FinishReason, LlmError, Message, Provider, Role, ToolCall,
    Usage,
};
use futures::StreamExt;
use futures::future::BoxFuture;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

/// A local Ollama server, using its native `/api/chat` endpoint (newline-delimited JSON).
#[derive(Debug)]
pub struct Ollama {
    client: reqwest::Client,
    base_url: String,
    model: String,
}

impl Ollama {
    /// `base_url` is the server root, for example `http://localhost:11434`.
    pub fn new(base_url: &str, model: impl Into<String>) -> Result<Self, LlmError> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| LlmError::NotConfigured(e.to_string()))?;
        Ok(Self {
            client,
            base_url: base_url.trim_end_matches('/').to_owned(),
            model: model.into(),
        })
    }

    pub(crate) fn build_body(&self, req: &ChatRequest) -> Value {
        let mut body = json!({
            "model": self.model,
            "messages": req.messages.iter().map(message_json).collect::<Vec<_>>(),
            "stream": true,
            "options": { "num_predict": req.max_tokens, "temperature": req.temperature },
        });
        if !req.tools.is_empty() {
            body["tools"] = req
                .tools
                .iter()
                .map(|t| {
                    json!({"type": "function", "function": {
                        "name": t.name, "description": t.description, "parameters": t.parameters
                    }})
                })
                .collect();
        }
        body
    }
}

fn message_json(m: &Message) -> Value {
    match m.role {
        Role::System => json!({"role": "system", "content": m.content}),
        Role::User => json!({"role": "user", "content": m.content}),
        Role::Assistant => {
            let mut v = json!({"role": "assistant", "content": m.content});
            if !m.tool_calls.is_empty() {
                // Ollama takes arguments as a JSON object, not a string.
                v["tool_calls"] = m
                    .tool_calls
                    .iter()
                    .map(|c| json!({"function": {"name": c.name, "arguments": c.arguments}}))
                    .collect();
            }
            v
        }
        Role::Tool => json!({
            "role": "tool",
            "content": m.content,
            "tool_name": m.tool_name,
        }),
    }
}

#[derive(Deserialize)]
struct Line {
    #[serde(default)]
    message: Option<WireMessage>,
    #[serde(default)]
    done: bool,
    done_reason: Option<String>,
    prompt_eval_count: Option<u32>,
    eval_count: Option<u32>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct WireMessage {
    #[serde(default)]
    content: String,
    #[serde(default)]
    tool_calls: Vec<WireToolCall>,
}

#[derive(Deserialize)]
struct WireToolCall {
    function: WireFunction,
}

#[derive(Deserialize)]
struct WireFunction {
    name: String,
    #[serde(default)]
    arguments: Value,
}

impl Provider for Ollama {
    fn name(&self) -> &str {
        "ollama"
    }

    fn stream(&self, request: ChatRequest) -> BoxFuture<'_, Result<EventStream, LlmError>> {
        Box::pin(async move {
            let http = self
                .client
                .post(format!("{}/api/chat", self.base_url))
                .json(&self.build_body(&request));
            let response = crate::wire_http::send_checked(http, "ollama").await?;
            let lines = ndjson_lines("ollama".to_owned(), response.bytes_stream());

            let events = async_stream::try_stream! {
                let mut lines = Box::pin(lines);
                let mut ordinal = 0usize;
                let mut saw_tool_call = false;
                let mut finished = false;
                while let Some(line) = lines.next().await {
                    let line = line?;
                    let parsed: Line = serde_json::from_str(&line).map_err(|e| LlmError::Protocol {
                        provider: "ollama".into(),
                        message: format!("bad stream line: {e}"),
                    })?;
                    if let Some(err) = parsed.error {
                        Err(LlmError::Protocol { provider: "ollama".into(), message: err })?;
                    }
                    if let Some(msg) = parsed.message {
                        if !msg.content.is_empty() {
                            yield Event::Text(msg.content);
                        }
                        for call in msg.tool_calls {
                            ordinal += 1;
                            saw_tool_call = true;
                            yield Event::ToolCall(ToolCall {
                                // Ollama does not assign ids; make stable ones for this turn.
                                id: format!("call_{ordinal}"),
                                name: call.function.name,
                                arguments: call.function.arguments,
                                extra: None,
                            });
                        }
                    }
                    if parsed.done {
                        let finish = if saw_tool_call {
                            FinishReason::ToolCalls
                        } else {
                            match parsed.done_reason.as_deref() {
                                Some("length") => FinishReason::Length,
                                Some("stop") | None => FinishReason::Stop,
                                Some(_) => FinishReason::Other,
                            }
                        };
                        let usage = parsed.prompt_eval_count.zip(parsed.eval_count).map(
                            |(p, c)| Usage { prompt_tokens: p, completion_tokens: c },
                        );
                        yield Event::Done { finish, usage };
                        finished = true;
                        break;
                    }
                }
                if !finished {
                    Err(LlmError::Protocol {
                        provider: "ollama".into(),
                        message: "stream ended before the final message".into(),
                    })?;
                }
            };
            Ok(Box::pin(events) as EventStream)
        })
    }
}
