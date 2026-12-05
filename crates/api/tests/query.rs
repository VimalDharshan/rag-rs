//! End to end over real HTTP: client -> rag-api -> agent -> OpenAI-compatible backend (mock).

use axum::Router;
use axum::body::Body;
use axum::response::IntoResponse;
use axum::routing::post;
use bytes::Bytes;
use futures::future::BoxFuture;
use futures::{StreamExt, stream};
use rag_agent::{Agent, AgentConfig, Search, SearchError};
use rag_api::{AppState, router};
use rag_core::{ChunkId, DocumentId, Hit, Query};
use rag_llm::OpenAiCompatible;
use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

struct OneHit;

impl Search for OneHit {
    fn search<'a>(&'a self, query: &'a Query) -> BoxFuture<'a, Result<Vec<Hit>, SearchError>> {
        // Only chunks of groups the caller sent may be returned; mimic a filtered index.
        let allowed = query.principal.groups.iter().any(|g| g == "public");
        Box::pin(async move {
            if !allowed {
                return Ok(vec![]);
            }
            let doc_id = DocumentId::from_source("policy.md");
            Ok(vec![Hit {
                chunk_id: ChunkId::new(doc_id, 0),
                doc_id,
                source: "policy.md".into(),
                title: None,
                section: Some("Refunds".into()),
                page: None,
                text: "Refunds are issued within 14 days.".into(),
                score: 1.0,
            }])
        })
    }
}

async fn spawn(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

async fn api_over(llm_url: &str) -> String {
    let provider = OpenAiCompatible::new("mock", llm_url, None, "m").unwrap();
    let agent = Agent::new(Arc::new(provider), Arc::new(OneHit), AgentConfig::default());
    spawn(router(Arc::new(AppState { agent }))).await
}

fn chunk(content: &str) -> String {
    format!(
        "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":{}}},\"finish_reason\":null}}]}}\n\n",
        serde_json::to_string(content).unwrap()
    )
}

#[tokio::test]
async fn streams_a_cited_answer_over_sse() {
    let body = format!(
        "{}{}{}{}",
        chunk("Refunds take 14 days "),
        chunk("[1]."),
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    let llm = spawn(Router::new().route(
        "/chat/completions",
        post(move || {
            let body = body.clone();
            async move { ([("content-type", "text/event-stream")], body) }
        }),
    ))
    .await;
    let api = api_over(&llm).await;

    let resp = reqwest::Client::new()
        .post(format!("{api}/query"))
        .header("x-rag-groups", "public")
        .json(&serde_json::json!({"question": "How long do refunds take?"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert!(
        resp.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    let text = resp.text().await.unwrap();

    let names: Vec<&str> = text
        .lines()
        .filter_map(|l| l.strip_prefix("event: "))
        .collect();
    assert_eq!(names.first(), Some(&"sources"), "{text}");
    assert!(names.contains(&"token"));
    assert_eq!(&names[names.len() - 2..], ["citations", "done"], "{text}");
    let citations = text
        .lines()
        .skip_while(|l| *l != "event: citations")
        .nth(1)
        .unwrap();
    assert!(
        citations.contains("policy.md") && citations.contains("chunk_id"),
        "{citations}"
    );
}

#[tokio::test]
async fn rejects_missing_groups_and_bad_bodies() {
    let api = api_over("http://127.0.0.1:9").await;
    let c = reqwest::Client::new();
    let q = |groups: Option<&str>, body: serde_json::Value| {
        let mut r = c.post(format!("{api}/query")).json(&body);
        if let Some(g) = groups {
            r = r.header("x-rag-groups", g);
        }
        r.send()
    };
    let ok = serde_json::json!({"question": "hi"});
    assert_eq!(
        q(None, ok.clone()).await.unwrap().status(),
        400,
        "no header must fail closed"
    );
    assert_eq!(q(Some(" , "), ok.clone()).await.unwrap().status(), 400);
    assert_eq!(
        q(Some("public"), serde_json::json!({"question": "  "}))
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        q(
            Some("public"),
            serde_json::json!({"question": "x", "extra": 1})
        )
        .await
        .unwrap()
        .status(),
        422
    );
    let huge = serde_json::json!({"question": "x".repeat(20_000)});
    assert_eq!(q(Some("public"), huge).await.unwrap().status(), 413);
    assert_eq!(
        c.get(format!("{api}/health"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "ok"
    );
}

#[tokio::test]
async fn upstream_failure_becomes_a_generic_error_event() {
    let llm = spawn(Router::new().route(
        "/chat/completions",
        post(|| async {
            (
                axum::http::StatusCode::UNAUTHORIZED,
                "secret-detail-from-upstream",
            )
                .into_response()
        }),
    ))
    .await;
    let api = api_over(&llm).await;
    let text = reqwest::Client::new()
        .post(format!("{api}/query"))
        .header("x-rag-groups", "public")
        .json(&serde_json::json!({"question": "hi"}))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(text.contains("event: error"), "{text}");
    assert!(
        !text.contains("secret-detail"),
        "upstream body must not reach the client: {text}"
    );
}

struct DropFlag(Arc<AtomicBool>);
impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// The done-when criterion: killing the client stops the LLM call.
#[tokio::test]
async fn client_disconnect_cancels_the_upstream_llm_request() {
    let llm_stopped = Arc::new(AtomicBool::new(false));
    let flag = llm_stopped.clone();
    let llm = spawn(Router::new().route(
        "/chat/completions",
        post(move || {
            let guard = DropFlag(flag.clone());
            async move {
                let first = Bytes::from(chunk("Refunds "));
                // One token, then the model "keeps thinking" forever.
                let body = stream::once(async move { Ok::<_, Infallible>(first) }).chain(
                    stream::unfold(guard, |g| async move {
                        futures::future::pending::<()>().await;
                        Some((Ok::<_, Infallible>(Bytes::new()), g))
                    }),
                );
                (
                    [("content-type", "text/event-stream")],
                    Body::from_stream(body),
                )
            }
        }),
    ))
    .await;
    let api = api_over(&llm).await;

    let resp = reqwest::Client::new()
        .post(format!("{api}/query"))
        .header("x-rag-groups", "public")
        .json(&serde_json::json!({"question": "refunds"}))
        .send()
        .await
        .unwrap();
    let mut body = resp.bytes_stream();
    // Read until the first token arrives, so the LLM call is definitely in flight.
    let mut seen = String::new();
    while !seen.contains("event: token") {
        let b = body.next().await.expect("stream ended early").unwrap();
        seen.push_str(&String::from_utf8_lossy(&b));
    }
    assert!(
        !llm_stopped.load(Ordering::SeqCst),
        "LLM call should still be running"
    );

    drop(body); // the client goes away

    let mut stopped = false;
    for _ in 0..50 {
        if llm_stopped.load(Ordering::SeqCst) {
            stopped = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        stopped,
        "upstream LLM request was not cancelled after the client disconnected"
    );
}
