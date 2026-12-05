//! LLM access behind a `Provider` trait: streaming events, tool calls, timeouts, retries with
//! backoff, and ordered fallback between providers.

mod error;
mod fallback;
mod ollama;
mod openai;
mod reliable;
mod types;
mod wire;
mod wire_http;

pub use error::LlmError;
pub use fallback::Fallback;
pub use ollama::Ollama;
pub use openai::OpenAiCompatible;
pub use reliable::{Policy, Reliable};
pub use types::{
    ChatRequest, Event, EventStream, FinishReason, Message, Provider, Role, ToolCall, ToolSpec,
    Usage,
};
