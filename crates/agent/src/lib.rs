//! Turns a question into a cited, streamed answer.
//!
//! The flow is a fixed workflow with one optional detour, not an open-ended agent: retrieve
//! for the question, let the model answer, and allow it to call one typed tool
//! (`search_documents`) a bounded number of times if the first context was not enough.
//! Every bound (steps, tokens, wall-clock time) is enforced here, not requested from the model.

mod agent;
mod citations;
mod context;
mod search;
mod tools;

pub use agent::{Agent, AgentConfig, AgentError, AgentEvent, StopReason};
pub use citations::extract_citations;
pub use context::{Context, Source, escape_text, estimate_tokens};
pub use search::{RetrieverSearch, Search, SearchError};
pub use tools::{SearchDocuments, ToolError, ToolInvocation, tool_specs};
