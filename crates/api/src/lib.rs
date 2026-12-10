//! HTTP surface: `POST /query` streams a cited answer over server-sent events.
//!
//! Cancellation needs no code of its own. When the client disconnects, the server drops the
//! response stream; that drops the agent stream, which drops the model stream, which closes the
//! upstream HTTP request. `tests/query.rs` checks the whole chain.
//!
//! Callers authenticate with an API key (`Authorization: Bearer ...`). The key maps to a user id
//! and groups held server-side; the request cannot choose its own groups. Order of checks:
//! authentication, rate limit, body validation, concurrency limit.

pub mod auth;
mod ratelimit;

pub use auth::{AuthError, KeyStore};
pub use ratelimit::RateLimiter;

use axum::Router;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures::{Stream, StreamExt};
use metrics_exporter_prometheus::PrometheusHandle;
use rag_agent::{Agent, AgentError, AgentEvent, estimate_tokens};
use serde::Deserialize;
use serde_json::json;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

const MAX_BODY_BYTES: usize = 16 * 1024;
const MAX_QUESTION_CHARS: usize = 2000;

/// Optional prices, to turn token counts into a cost counter. Zero means "unknown".
#[derive(Debug, Clone, Copy, Default)]
pub struct Prices {
    pub input_per_million_usd: f64,
    pub output_per_million_usd: f64,
}

pub struct AppState {
    pub agent: Agent,
    pub keys: KeyStore,
    pub limiter: RateLimiter,
    /// Limits queries in flight across all callers.
    pub concurrency: Arc<Semaphore>,
    /// Prometheus renderer; `/metrics` exists only with a handle and a token.
    pub metrics: Option<PrometheusHandle>,
    pub metrics_token: Option<String>,
    pub prices: Prices,
}

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/metrics", get(metrics_endpoint))
        .route("/query", post(query))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(state)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct QueryRequest {
    question: String,
}

struct ApiError {
    status: StatusCode,
    message: String,
    headers: Vec<(header::HeaderName, HeaderValue)>,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            headers: Vec::new(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut resp = (self.status, axum::Json(json!({ "error": self.message }))).into_response();
        for (k, v) in self.headers {
            resp.headers_mut().insert(k, v);
        }
        resp
    }
}

fn unauthorized() -> ApiError {
    metrics::counter!("rag_auth_failures_total").increment(1);
    let mut e = ApiError::new(StatusCode::UNAUTHORIZED, "missing or invalid API key");
    e.headers
        .push((header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer")));
    e
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then_some(token.trim())
}

async fn metrics_endpoint(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let (Some(handle), Some(expected)) = (&state.metrics, &state.metrics_token) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // Same digest comparison as API keys, so the check is constant time.
    let ok = bearer(&headers)
        .is_some_and(|t| blake3::hash(t.as_bytes()) == blake3::hash(expected.as_bytes()));
    if !ok {
        return unauthorized().into_response();
    }
    (
        [(header::CONTENT_TYPE, "text/plain; version=0.0.4")],
        handle.render(),
    )
        .into_response()
}

async fn query(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Result<axum::Json<QueryRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let principal = bearer(&headers)
        .and_then(|k| state.keys.authenticate(k))
        .ok_or_else(unauthorized)?;

    if let Err(wait) = state.limiter.check(&principal.id) {
        metrics::counter!("rag_rate_limited_total").increment(1);
        let secs = wait.as_secs().max(1);
        let mut e = ApiError::new(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
        if let Ok(v) = HeaderValue::from_str(&secs.to_string()) {
            e.headers.push((header::RETRY_AFTER, v));
        }
        return Err(e);
    }

    let axum::Json(req) = body.map_err(|e| ApiError::new(e.status(), e.body_text()))?;
    let question = req.question.trim().to_owned();
    if question.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "`question` must not be empty",
        ));
    }
    if question.chars().count() > MAX_QUESTION_CHARS {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("`question` must be at most {MAX_QUESTION_CHARS} characters"),
        ));
    }

    let permit = Arc::clone(&state.concurrency)
        .try_acquire_owned()
        .map_err(|_| {
            metrics::counter!("rag_busy_rejected_total").increment(1);
            ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "server is busy")
        })?;

    tracing::info!(user = %principal.id, groups = principal.groups.len(), "query started");
    let prices = state.prices;
    let mut watch = Watch::new(prices);
    let events = state
        .agent
        .run(question, principal)
        .filter_map(move |item| {
            // The permit lives as long as this closure, so it is released when the stream ends
            // or is dropped by a disconnect.
            let _held = &permit;
            watch.observe(&item);
            std::future::ready(to_sse(item).map(Ok))
        });
    Ok(Sse::new(events).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}

/// Records request-level metrics. If the stream is dropped before it finished, the request is
/// counted as cancelled.
struct Watch {
    started: Instant,
    first_token: bool,
    finished: bool,
    prices: Prices,
    /// The model request that has not been answered in full yet, if any.
    open: Option<OpenCall>,
}

struct OpenCall {
    prompt_estimate: u32,
    /// Text received from this request so far.
    text: String,
}

/// Adds tokens, and their cost if prices are known, under a `source` label so that estimates are
/// never summed into provider-reported counts by accident.
fn record_usage(prices: Prices, prompt: u32, completion: u32, source: &'static str) {
    metrics::counter!("rag_llm_tokens_total", "kind" => "prompt", "source" => source)
        .increment(u64::from(prompt));
    metrics::counter!("rag_llm_tokens_total", "kind" => "completion", "source" => source)
        .increment(u64::from(completion));
    let micro = f64::from(prompt) * prices.input_per_million_usd
        + f64::from(completion) * prices.output_per_million_usd;
    if micro > 0.0 {
        // Dollars per million tokens times tokens equals micro-dollars.
        metrics::counter!("rag_llm_cost_microusd_total", "source" => source)
            .increment(micro.round() as u64);
    }
}

impl Watch {
    fn new(prices: Prices) -> Self {
        Self {
            started: Instant::now(),
            first_token: false,
            finished: false,
            prices,
            open: None,
        }
    }

    /// Accounts for a model request that never completed, from what is known locally.
    fn estimate_open_call(&mut self, source: &'static str) {
        if let Some(call) = self.open.take() {
            let completion = estimate_tokens(&call.text) as u32;
            record_usage(self.prices, call.prompt_estimate, completion, source);
        }
    }

    fn observe(&mut self, item: &Result<AgentEvent, AgentError>) {
        match item {
            Ok(AgentEvent::ModelCall { prompt_estimate }) => {
                self.open = Some(OpenCall {
                    prompt_estimate: *prompt_estimate,
                    text: String::new(),
                });
            }
            Ok(AgentEvent::Token(t)) => {
                if let Some(call) = &mut self.open {
                    call.text.push_str(t);
                }
                if !self.first_token {
                    self.first_token = true;
                    metrics::histogram!("rag_time_to_first_token_seconds")
                        .record(self.started.elapsed().as_secs_f64());
                }
            }
            Ok(AgentEvent::ModelReply {
                usage,
                completion_estimate,
            }) => {
                let call = self.open.take();
                match usage {
                    Some(u) => record_usage(
                        self.prices,
                        u.prompt_tokens,
                        u.completion_tokens,
                        "provider",
                    ),
                    None => record_usage(
                        self.prices,
                        call.map_or(0, |c| c.prompt_estimate),
                        *completion_estimate,
                        "estimated_no_usage",
                    ),
                }
            }
            Ok(AgentEvent::Done { stop, .. }) => {
                // A request still open here was cut off by the time limit.
                self.estimate_open_call("estimated_timeout");
                self.finish(&format!("{stop:?}").to_lowercase());
            }
            Err(_) => {
                // A request that failed before any text may never have reached the model, so
                // only one that had started to answer is counted.
                if self.open.as_ref().is_some_and(|c| !c.text.is_empty()) {
                    self.estimate_open_call("estimated_error");
                }
                self.open = None;
                self.finish("error");
            }
            _ => {}
        }
    }

    fn finish(&mut self, outcome: &str) {
        self.finished = true;
        metrics::counter!("rag_requests_total", "outcome" => outcome.to_owned()).increment(1);
        metrics::histogram!("rag_request_seconds").record(self.started.elapsed().as_secs_f64());
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if !self.finished {
            self.estimate_open_call("estimated_cancelled");
            self.finish("cancelled");
        }
    }
}

/// The event sent to the client; `None` for events that are only for accounting.
fn to_sse(item: Result<AgentEvent, AgentError>) -> Option<Event> {
    let (name, data) = match item {
        Ok(AgentEvent::ModelCall { .. } | AgentEvent::ModelReply { .. }) => return None,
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
    Some(
        Event::default()
            .event(name)
            .json_data(data)
            .unwrap_or_else(|_| Event::default().event("error").data("{}")),
    )
}
