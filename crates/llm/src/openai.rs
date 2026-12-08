use crate::wire::sse_data;
use crate::{
    ChatRequest, Event, EventStream, FinishReason, LlmError, Message, Provider, Role, ToolCall,
    Usage,
};
use futures::StreamExt;
use futures::future::BoxFuture;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

/// Any server that speaks the OpenAI Chat Completions streaming protocol: OpenAI itself, Gemini's
/// OpenAI-compatible endpoint, vLLM, and others. `base_url` ends just before `/chat/completions`
/// (for example `https://api.openai.com/v1`).
pub struct OpenAiCompatible {
    name: String,
    client: reqwest::Client,
    base_url: String,
    api_key: Option<String>,
    model: String,
}

// Hand-written so the API key can never end up in a log line.
impl std::fmt::Debug for OpenAiCompatible {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiCompatible")
            .field("name", &self.name)
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

impl OpenAiCompatible {
    pub fn new(
        name: impl Into<String>,
        base_url: &str,
        api_key: Option<String>,
        model: impl Into<String>,
    ) -> Result<Self, LlmError> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| LlmError::NotConfigured(e.to_string()))?;
        Ok(Self {
            name: name.into(),
            client,
            base_url: base_url.trim_end_matches('/').to_owned(),
            api_key,
            model: model.into(),
        })
    }

    pub(crate) fn build_body(&self, req: &ChatRequest) -> Value {
        let mut body = json!({
            "model": self.model,
            "messages": req.messages.iter().map(message_json).collect::<Vec<_>>(),
            "stream": true,
            "stream_options": { "include_usage": true },
            "max_completion_tokens": req.max_tokens,
            "temperature": req.temperature,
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
            body["tool_choice"] = json!("auto");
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
                v["tool_calls"] = m
                    .tool_calls
                    .iter()
                    .map(|c| {
                        let mut call = json!({"id": c.id, "type": "function", "function": {
                            "name": c.name, "arguments": c.arguments.to_string()
                        }});
                        if let Some(extra) = &c.extra {
                            call["extra_content"] = extra.clone();
                        }
                        call
                    })
                    .collect();
            }
            v
        }
        Role::Tool => json!({
            "role": "tool",
            "tool_call_id": m.tool_call_id,
            "content": m.content,
        }),
    }
}

#[derive(Deserialize)]
struct Chunk {
    #[serde(default)]
    choices: Vec<Choice>,
    usage: Option<WireUsage>,
    error: Option<Value>,
}

#[derive(Deserialize)]
struct Choice {
    #[serde(default)]
    delta: Delta,
    finish_reason: Option<String>,
}

#[derive(Deserialize, Default)]
struct Delta {
    content: Option<String>,
    tool_calls: Option<Vec<ToolFragment>>,
}

#[derive(Deserialize)]
struct ToolFragment {
    #[serde(default)]
    index: usize,
    id: Option<String>,
    function: Option<FunctionFragment>,
    extra_content: Option<Value>,
}

#[derive(Deserialize)]
struct FunctionFragment {
    name: Option<String>,
    arguments: Option<String>,
}

#[derive(Deserialize)]
struct WireUsage {
    #[serde(default)]
    prompt_tokens: u32,
    #[serde(default)]
    completion_tokens: u32,
}

/// Accumulates one tool call across stream fragments.
#[derive(Default)]
struct PendingCall {
    id: Option<String>,
    name: String,
    arguments: String,
    extra: Option<Value>,
}

fn finish_reason(s: &str) -> FinishReason {
    match s {
        "stop" => FinishReason::Stop,
        "length" => FinishReason::Length,
        "tool_calls" | "function_call" => FinishReason::ToolCalls,
        _ => FinishReason::Other,
    }
}

impl Provider for OpenAiCompatible {
    fn name(&self) -> &str {
        &self.name
    }

    fn stream(&self, request: ChatRequest) -> BoxFuture<'_, Result<EventStream, LlmError>> {
        Box::pin(async move {
            let mut http = self
                .client
                .post(format!("{}/chat/completions", self.base_url))
                .json(&self.build_body(&request));
            if let Some(key) = &self.api_key {
                http = http.bearer_auth(key);
            }
            let response = crate::wire_http::send_checked(http, &self.name).await?;
            let provider = self.name.clone();
            let frames = sse_data(provider.clone(), response.bytes_stream());

            let events = async_stream::try_stream! {
                let mut frames = Box::pin(frames);
                let mut pending: BTreeMap<usize, PendingCall> = BTreeMap::new();
                let mut finish = FinishReason::Other;
                let mut usage: Option<Usage> = None;
                let mut done = false;
                let mut flushed_calls = 0usize;

                while let Some(frame) = frames.next().await {
                    let frame = frame?;
                    if frame.trim() == "[DONE]" {
                        done = true;
                        break;
                    }
                    let chunk: Chunk = serde_json::from_str(&frame).map_err(|e| LlmError::Protocol {
                        provider: provider.clone(),
                        message: format!("bad stream frame: {e}"),
                    })?;
                    if let Some(err) = chunk.error {
                        Err(LlmError::Protocol {
                            provider: provider.clone(),
                            message: format!("error in stream: {err}"),
                        })?;
                    }
                    if let Some(u) = chunk.usage {
                        usage = Some(Usage {
                            prompt_tokens: u.prompt_tokens,
                            completion_tokens: u.completion_tokens,
                        });
                    }
                    for choice in chunk.choices {
                        if let Some(text) = choice.delta.content.filter(|t| !t.is_empty()) {
                            yield Event::Text(text);
                        }
                        for frag in choice.delta.tool_calls.unwrap_or_default() {
                            let call = pending.entry(frag.index).or_default();
                            if let Some(id) = frag.id.filter(|i| !i.is_empty()) {
                                call.id = Some(id);
                            }
                            if let Some(extra) = frag.extra_content {
                                call.extra = Some(extra);
                            }
                            if let Some(f) = frag.function {
                                if let Some(n) = f.name {
                                    call.name.push_str(&n);
                                }
                                if let Some(a) = f.arguments {
                                    call.arguments.push_str(&a);
                                }
                            }
                        }
                        if let Some(reason) = choice.finish_reason {
                            finish = finish_reason(&reason);
                            // The call is complete once the model reports it finished.
                            for (_, call) in std::mem::take(&mut pending) {
                                flushed_calls += 1;
                                yield Event::ToolCall(into_tool_call(call, flushed_calls));
                            }
                        }
                    }
                }
                if !done {
                    Err(LlmError::Protocol {
                        provider: provider.clone(),
                        message: "stream ended before [DONE]".into(),
                    })?;
                }
                // Some servers omit the finish reason on tool-call turns.
                for (_, call) in std::mem::take(&mut pending) {
                    flushed_calls += 1;
                    finish = FinishReason::ToolCalls;
                    yield Event::ToolCall(into_tool_call(call, flushed_calls));
                }
                yield Event::Done { finish, usage };
            };
            Ok(Box::pin(events) as EventStream)
        })
    }
}

fn into_tool_call(call: PendingCall, ordinal: usize) -> ToolCall {
    let arguments = if call.arguments.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&call.arguments).unwrap_or(Value::String(call.arguments))
    };
    ToolCall {
        id: call.id.unwrap_or_else(|| format!("call_{ordinal}")),
        name: call.name,
        arguments,
        extra: call.extra,
    }
}
