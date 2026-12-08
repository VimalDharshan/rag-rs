//! Provider tests against local mock servers that speak the real wire formats.

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use bytes::Bytes;
use futures::{StreamExt, stream};
use rag_llm::{
    ChatRequest, Event, EventStream, Fallback, FinishReason, LlmError, Message, Ollama,
    OpenAiCompatible, Policy, Provider, Reliable, ToolSpec, Usage,
};
use serde_json::{Value, json};
use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

async fn spawn(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn request() -> ChatRequest {
    ChatRequest {
        messages: vec![Message::system("be brief"), Message::user("hi")],
        tools: vec![],
        max_tokens: 64,
        temperature: 0.0,
    }
}

fn sse(body: &'static str) -> Response {
    ([("content-type", "text/event-stream")], body).into_response()
}

async fn collect(stream: EventStream) -> Result<Vec<Event>, LlmError> {
    let mut out = Vec::new();
    let mut stream = stream;
    while let Some(ev) = stream.next().await {
        out.push(ev?);
    }
    Ok(out)
}

const OPENAI_TEXT: &str = concat!(
    "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hel\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    "data: {\"id\":\"c1\",\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":2,\"total_tokens\":14}}\n\n",
    "data: [DONE]\n\n",
);

const OPENAI_TOOL: &str = concat!(
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_abc\",\"type\":\"function\",\"function\":{\"name\":\"search_documents\",\"arguments\":\"\"}}]},\"finish_reason\":null}]}\n\n",
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"query\\\":\\\"ref\"}}]},\"finish_reason\":null}]}\n\n",
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"unds\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
    "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
    "data: [DONE]\n\n",
);

/// Authorization header and JSON body of each request received.
type Captured = Vec<(Option<String>, Value)>;

#[derive(Clone, Default)]
struct Seen(Arc<std::sync::Mutex<Captured>>);

async fn echo_openai(State(seen): State<Seen>, headers: HeaderMap, body: String) -> Response {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    seen.0
        .lock()
        .unwrap()
        .push((auth, serde_json::from_str(&body).unwrap()));
    sse(OPENAI_TEXT)
}

#[tokio::test]
async fn openai_streams_text_and_usage_and_sends_documented_request() {
    let seen = Seen::default();
    let url = spawn(
        Router::new()
            .route("/v1/chat/completions", post(echo_openai))
            .with_state(seen.clone()),
    )
    .await;
    let p = OpenAiCompatible::new("hosted", &format!("{url}/v1/"), Some("sekret".into()), "m1")
        .unwrap();

    let mut req = request();
    req.tools = vec![ToolSpec {
        name: "search_documents".into(),
        description: "search".into(),
        parameters: json!({"type": "object", "properties": {"query": {"type": "string"}}}),
    }];
    let events = collect(p.stream(req).await.unwrap()).await.unwrap();
    assert_eq!(
        events,
        vec![
            Event::Text("Hel".into()),
            Event::Text("lo".into()),
            Event::Done {
                finish: FinishReason::Stop,
                usage: Some(Usage {
                    prompt_tokens: 12,
                    completion_tokens: 2
                }),
            },
        ]
    );

    let (auth, body) = seen.0.lock().unwrap()[0].clone();
    assert_eq!(auth.as_deref(), Some("Bearer sekret"));
    assert_eq!(body["model"], "m1");
    assert_eq!(body["stream"], true);
    assert_eq!(body["stream_options"]["include_usage"], true);
    assert_eq!(body["max_completion_tokens"], 64);
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["tools"][0]["type"], "function");
    assert_eq!(body["tools"][0]["function"]["name"], "search_documents");
    assert_eq!(body["tool_choice"], "auto");
    // Debug output must not reveal the key.
    assert!(!format!("{p:?}").contains("sekret"));
}

#[tokio::test]
async fn openai_assembles_fragmented_tool_calls() {
    let url =
        spawn(Router::new().route("/chat/completions", post(|| async { sse(OPENAI_TOOL) }))).await;
    let p = OpenAiCompatible::new("hosted", &url, None, "m").unwrap();
    let events = collect(p.stream(request()).await.unwrap()).await.unwrap();
    assert_eq!(events.len(), 2);
    match &events[0] {
        Event::ToolCall(c) => {
            assert_eq!(c.id, "call_abc");
            assert_eq!(c.name, "search_documents");
            assert_eq!(c.arguments, json!({"query": "refunds"}));
        }
        other => panic!("expected tool call, got {other:?}"),
    }
    assert!(matches!(
        events[1],
        Event::Done {
            finish: FinishReason::ToolCalls,
            ..
        }
    ));
}

#[tokio::test]
async fn openai_serialises_tool_results_for_the_next_turn() {
    let seen = Seen::default();
    let url = spawn(
        Router::new()
            .route("/chat/completions", post(echo_openai))
            .with_state(seen.clone()),
    )
    .await;
    let p = OpenAiCompatible::new("hosted", &url, None, "m").unwrap();
    let call = rag_llm::ToolCall {
        id: "call_1".into(),
        name: "search_documents".into(),
        arguments: json!({"query": "x"}),
        extra: Some(json!({"google": {"thought_signature": "sig"}})),
    };
    let mut req = request();
    req.messages
        .push(Message::assistant("", vec![call.clone()]));
    req.messages
        .push(Message::tool_result(&call, "result text"));
    collect(p.stream(req).await.unwrap()).await.unwrap();

    let body = seen.0.lock().unwrap()[0].1.clone();
    let assistant = &body["messages"][2];
    assert_eq!(assistant["tool_calls"][0]["id"], "call_1");
    // OpenAI wants arguments as a JSON string.
    assert_eq!(
        assistant["tool_calls"][0]["function"]["arguments"],
        "{\"query\":\"x\"}"
    );
    // Gemini rejects the follow-up unless its signature comes back on the call.
    assert_eq!(
        assistant["tool_calls"][0]["extra_content"]["google"]["thought_signature"],
        "sig"
    );
    let tool = &body["messages"][3];
    assert_eq!(tool["role"], "tool");
    assert_eq!(tool["tool_call_id"], "call_1");
}

#[tokio::test]
async fn openai_keeps_extra_content_of_a_streamed_tool_call() {
    let reply = "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"id\":\"c\",\"type\":\"function\",\"extra_content\":{\"google\":{\"thought_signature\":\"sig\"}},\"function\":{\"name\":\"t\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"stop\"}]}

data: [DONE]

";
    let url =
        spawn(Router::new().route("/chat/completions", post(move || async move { sse(reply) })))
            .await;
    let p = OpenAiCompatible::new("hosted", &url, None, "m").unwrap();
    let events = collect(p.stream(request()).await.unwrap()).await.unwrap();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, rag_llm::Event::ToolCall(c)
            if c.extra == Some(json!({"google": {"thought_signature": "sig"}})))),
        "{events:?}"
    );
}

#[tokio::test]
async fn openai_truncated_stream_is_an_error_not_a_silent_success() {
    let truncated = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"par\"},\"finish_reason\":null}]}\n\n";
    let url = spawn(Router::new().route(
        "/chat/completions",
        post(move || async move { sse(truncated) }),
    ))
    .await;
    let p = OpenAiCompatible::new("hosted", &url, None, "m").unwrap();
    let err = collect(p.stream(request()).await.unwrap())
        .await
        .unwrap_err();
    assert!(matches!(err, LlmError::Protocol { .. }), "{err}");
}

#[tokio::test]
async fn ollama_streams_ndjson_text_tool_calls_and_usage() {
    let text = concat!(
        "{\"model\":\"m\",\"message\":{\"role\":\"assistant\",\"content\":\"The\"},\"done\":false}\n",
        "{\"model\":\"m\",\"message\":{\"role\":\"assistant\",\"content\":\" end\"},\"done\":false}\n",
        "{\"model\":\"m\",\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done_reason\":\"stop\",\"done\":true,\"prompt_eval_count\":7,\"eval_count\":3}\n",
    );
    let url =
        spawn(Router::new().route("/api/chat", post(move || async move { text.to_owned() }))).await;
    let p = Ollama::new(&url, "m").unwrap();
    let events = collect(p.stream(request()).await.unwrap()).await.unwrap();
    assert_eq!(
        events,
        vec![
            Event::Text("The".into()),
            Event::Text(" end".into()),
            Event::Done {
                finish: FinishReason::Stop,
                usage: Some(Usage {
                    prompt_tokens: 7,
                    completion_tokens: 3
                }),
            },
        ]
    );

    let tool = concat!(
        "{\"message\":{\"role\":\"assistant\",\"content\":\"\",\"tool_calls\":[{\"function\":{\"name\":\"search_documents\",\"arguments\":{\"query\":\"refunds\"}}}]},\"done\":false}\n",
        "{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done_reason\":\"stop\",\"done\":true}\n",
    );
    let url =
        spawn(Router::new().route("/api/chat", post(move || async move { tool.to_owned() }))).await;
    let events = collect(
        Ollama::new(&url, "m")
            .unwrap()
            .stream(request())
            .await
            .unwrap(),
    )
    .await
    .unwrap();
    match &events[0] {
        Event::ToolCall(c) => {
            assert_eq!(c.name, "search_documents");
            assert_eq!(c.arguments, json!({"query": "refunds"}));
            assert_eq!(c.id, "call_1");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        events[1],
        Event::Done {
            finish: FinishReason::ToolCalls,
            ..
        }
    ));
}

#[tokio::test]
async fn ollama_request_uses_native_shape() {
    let seen = Seen::default();
    async fn capture(State(seen): State<Seen>, body: String) -> String {
        seen.0
            .lock()
            .unwrap()
            .push((None, serde_json::from_str(&body).unwrap()));
        "{\"message\":{\"content\":\"\"},\"done\":true}\n".into()
    }
    let url = spawn(
        Router::new()
            .route("/api/chat", post(capture))
            .with_state(seen.clone()),
    )
    .await;
    let p = Ollama::new(&url, "llama-x").unwrap();
    let call = rag_llm::ToolCall {
        id: "call_1".into(),
        name: "t".into(),
        arguments: json!({"a": 1}),
        extra: None,
    };
    let mut req = request();
    req.messages
        .push(Message::assistant("", vec![call.clone()]));
    req.messages.push(Message::tool_result(&call, "out"));
    collect(p.stream(req).await.unwrap()).await.unwrap();
    let body = seen.0.lock().unwrap()[0].1.clone();
    assert_eq!(body["model"], "llama-x");
    assert_eq!(body["options"]["num_predict"], 64);
    // Arguments stay an object, and the tool result is matched by name.
    assert_eq!(
        body["messages"][2]["tool_calls"][0]["function"]["arguments"],
        json!({"a": 1})
    );
    assert_eq!(body["messages"][3]["tool_name"], "t");
}

fn fast_policy(retries: u32) -> Policy {
    Policy {
        first_event_timeout: Duration::from_secs(2),
        idle_timeout: Duration::from_millis(300),
        max_retries: retries,
        backoff_base: Duration::from_millis(5),
        backoff_max: Duration::from_millis(20),
    }
}

#[tokio::test]
async fn reliable_retries_rate_limits_then_succeeds() {
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    let app = Router::new().route(
        "/chat/completions",
        post(move || {
            let n = h.fetch_add(1, Ordering::SeqCst);
            async move {
                if n < 2 {
                    (StatusCode::TOO_MANY_REQUESTS, "slow down").into_response()
                } else {
                    sse(OPENAI_TEXT)
                }
            }
        }),
    );
    let url = spawn(app).await;
    let inner = Arc::new(OpenAiCompatible::new("hosted", &url, None, "m").unwrap());
    let p = Reliable::new(inner, fast_policy(3));
    let events = collect(p.stream(request()).await.unwrap()).await.unwrap();
    assert!(matches!(events.last(), Some(Event::Done { .. })));
    assert_eq!(hits.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn reliable_does_not_retry_client_errors_and_stops_after_max_retries() {
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    let app = Router::new().route(
        "/chat/completions",
        post(move || {
            h.fetch_add(1, Ordering::SeqCst);
            async { (StatusCode::UNAUTHORIZED, "bad key").into_response() }
        }),
    );
    let url = spawn(app).await;
    let p = Reliable::new(
        Arc::new(OpenAiCompatible::new("hosted", &url, None, "m").unwrap()),
        fast_policy(3),
    );
    assert!(matches!(
        p.stream(request()).await,
        Err(LlmError::Http { status: 401, .. })
    ));
    assert_eq!(hits.load(Ordering::SeqCst), 1, "401 must not be retried");

    let hits2 = Arc::new(AtomicUsize::new(0));
    let h2 = hits2.clone();
    let app = Router::new().route(
        "/chat/completions",
        post(move || {
            h2.fetch_add(1, Ordering::SeqCst);
            async { StatusCode::INTERNAL_SERVER_ERROR.into_response() }
        }),
    );
    let url = spawn(app).await;
    let p = Reliable::new(
        Arc::new(OpenAiCompatible::new("hosted", &url, None, "m").unwrap()),
        fast_policy(2),
    );
    assert!(p.stream(request()).await.is_err());
    assert_eq!(hits2.load(Ordering::SeqCst), 3, "1 attempt + 2 retries");
}

#[tokio::test]
async fn fallback_moves_to_the_next_provider_when_the_first_fails() {
    let bad = spawn(Router::new().route(
        "/chat/completions",
        post(|| async { StatusCode::SERVICE_UNAVAILABLE.into_response() }),
    ))
    .await;
    let good = spawn(Router::new().route("/api/chat", post(|| async {
        "{\"message\":{\"content\":\"local\"},\"done\":false}\n{\"message\":{\"content\":\"\"},\"done\":true}\n".to_owned()
    })))
    .await;
    let hosted: Arc<dyn Provider> = Arc::new(Reliable::new(
        Arc::new(OpenAiCompatible::new("hosted", &bad, None, "m").unwrap()),
        fast_policy(1),
    ));
    let local: Arc<dyn Provider> = Arc::new(Reliable::new(
        Arc::new(Ollama::new(&good, "m").unwrap()),
        fast_policy(1),
    ));
    let chain = Fallback::new(vec![hosted.clone(), local]);
    let events = collect(chain.stream(request()).await.unwrap())
        .await
        .unwrap();
    assert_eq!(events[0], Event::Text("local".into()));

    let only_bad = Fallback::new(vec![hosted]);
    let err = only_bad.stream(request()).await.err().unwrap();
    assert!(matches!(err, LlmError::AllFailed(_)), "{err}");
    assert!(matches!(
        Fallback::new(vec![]).stream(request()).await.err().unwrap(),
        LlmError::NotConfigured(_)
    ));
}

#[tokio::test]
async fn reliable_times_out_a_stream_that_stalls_after_the_first_event() {
    // First event immediately, then silence while the connection stays open.
    let app = Router::new().route(
        "/chat/completions",
        post(|| async {
            let first = Bytes::from_static(
                b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"a\"},\"finish_reason\":null}]}\n\n",
            );
            let body = stream::once(async move { Ok::<_, Infallible>(first) })
                .chain(stream::pending());
            ([("content-type", "text/event-stream")], Body::from_stream(body))
        }),
    );
    let url = spawn(app).await;
    let p = Reliable::new(
        Arc::new(OpenAiCompatible::new("hosted", &url, None, "m").unwrap()),
        fast_policy(0),
    );
    let mut stream = p.stream(request()).await.unwrap();
    assert_eq!(
        stream.next().await.unwrap().unwrap(),
        Event::Text("a".into())
    );
    let err = stream.next().await.unwrap().unwrap_err();
    assert!(matches!(err, LlmError::Timeout { .. }), "{err}");
    assert!(stream.next().await.is_none());
}
