//! HTTP surface: `POST /query` streams a cited answer over server-sent events.
//!
//! Cancellation needs no code of its own. When the client disconnects, the server drops the
//! response stream; that drops the agent stream, which drops the model stream, which closes the
//! upstream HTTP request. `tests/cancel.rs` checks the whole chain.
//!
//! Authentication is not part of this phase. Callers state their groups in the
//! `x-rag-groups` header, which is a development stand-in: anyone who can reach the port
//! can claim any group. Bind to loopback until API keys or JWTs replace it.

use axum::Router;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures::{Stream, StreamExt};
use rag_agent::{Agent, AgentError, AgentEvent};
use rag_core::Principal;
use serde::Deserialize;
use serde_json::json;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

/// Header carrying the caller's groups, comma separated. Development only.
pub const GROUPS_HEADER: &str = "x-rag-groups";

const MAX_BODY_BYTES: usize = 16 * 1024;
const MAX_QUESTION_CHARS: usize = 2000;
const MAX_GROUPS: usize = 32;
const MAX_GROUP_CHARS: usize = 64;

pub struct AppState {
    pub agent: Agent,
}

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/query", post(query))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(state)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct QueryRequest {
    question: String,
}

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, axum::Json(json!({ "error": self.1 }))).into_response()
    }
}

fn bad_request(msg: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg.into())
}

/// Fails closed: a missing or empty header is an error, never "all groups" or "no filter".
fn groups_from(headers: &HeaderMap) -> Result<Vec<String>, ApiError> {
    let raw = headers
        .get(GROUPS_HEADER)
        .ok_or_else(|| bad_request(format!("missing `{GROUPS_HEADER}` header")))?
        .to_str()
        .map_err(|_| bad_request(format!("`{GROUPS_HEADER}` must be ASCII")))?;
    let groups: Vec<String> = raw
        .split(',')
        .map(str::trim)
        .filter(|g| !g.is_empty())
        .map(str::to_owned)
        .collect();
    if groups.is_empty() {
        return Err(bad_request(format!("`{GROUPS_HEADER}` lists no groups")));
    }
    if groups.len() > MAX_GROUPS || groups.iter().any(|g| g.len() > MAX_GROUP_CHARS) {
        return Err(bad_request(format!("`{GROUPS_HEADER}` is too large")));
    }
    Ok(groups)
}

async fn query(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Result<axum::Json<QueryRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let groups = groups_from(&headers)?;
    let axum::Json(req) = body.map_err(|e| ApiError(e.status(), e.body_text()))?;
    let question = req.question.trim().to_owned();
    if question.is_empty() {
        return Err(bad_request("`question` must not be empty"));
    }
    if question.chars().count() > MAX_QUESTION_CHARS {
        return Err(bad_request(format!(
            "`question` must be at most {MAX_QUESTION_CHARS} characters"
        )));
    }

    tracing::info!(groups = groups.len(), "query started");
    let principal = Principal {
        id: "dev".into(),
        groups,
    };
    let events = state
        .agent
        .run(question, principal)
        .map(|item| Ok(to_sse(item)));
    Ok(Sse::new(events).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}

fn to_sse(item: Result<AgentEvent, AgentError>) -> Event {
    let (name, data) = match item {
        Ok(AgentEvent::Sources(s)) => ("sources", json!({ "sources": s })),
        Ok(AgentEvent::ToolCall { query }) => (
            "tool_call",
            json!({ "tool": "search_documents", "query": query }),
        ),
        Ok(AgentEvent::Token(t)) => ("token", json!({ "text": t })),
        Ok(AgentEvent::Citations {
            sources,
            invalid_markers,
        }) => (
            "citations",
            json!({ "sources": sources, "invalid_markers": invalid_markers }),
        ),
        Ok(AgentEvent::Done { stop, steps, usage }) => (
            "done",
            json!({
                "stop": stop,
                "steps": steps,
                "prompt_tokens": usage.prompt_tokens,
                "completion_tokens": usage.completion_tokens,
            }),
        ),
        Err(e) => {
            // The cause can name upstream hosts or quota details; keep it in the log only.
            tracing::error!(error = %e, "query failed");
            let public = match e {
                AgentError::Search(_) => "retrieval failed",
                AgentError::Llm(_) => "the language model backend failed",
            };
            ("error", json!({ "error": public }))
        }
    };
    Event::default()
        .event(name)
        .json_data(data)
        .unwrap_or_else(|_| Event::default().event("error").data("{}"))
}
