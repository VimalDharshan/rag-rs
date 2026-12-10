//! End to end over real HTTP: client -> rag-api -> agent -> OpenAI-compatible backend (mock).

use axum::Router;
use axum::body::Body;
use axum::response::IntoResponse;
use axum::routing::post;
use bytes::Bytes;
use futures::future::BoxFuture;
use futures::{StreamExt, stream};
use rag_agent::{Agent, AgentConfig, Search, SearchError};
use rag_api::{AppState, KeyStore, Prices, RateLimiter, router};
use rag_core::{ChunkId, DocumentId, Hit, Query};
use rag_llm::OpenAiCompatible;
use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A filtered index: the "policy" chunk is public, the "salaries" chunk needs group `hr`.
struct TwoDocs;

fn doc(source: &str, text: &str) -> Hit {
    let doc_id = DocumentId::from_source(source);
    Hit {
        chunk_id: ChunkId::new(doc_id, 0),
        doc_id,
        source: source.into(),
        title: None,
        section: Some("Section".into()),
        page: None,
        page_end: None,
        version: None,
        modified: None,
        text: text.into(),
        score: 1.0,
    }
}

impl Search for TwoDocs {
    fn search<'a>(&'a self, query: &'a Query) -> BoxFuture<'a, Result<Vec<Hit>, SearchError>> {
        let groups = query.principal.groups.clone();
        Box::pin(async move {
            let mut hits = Vec::new();
            if groups.iter().any(|g| g == "public") {
                hits.push(doc("policy.md", "Refunds are issued within 14 days."));
            }
            if groups.iter().any(|g| g == "hr") {
                hits.push(doc("salaries.md", "The CEO earns 1,000,000."));
            }
            Ok(hits)
        })
    }
}

async fn spawn(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

struct TestApi {
    url: String,
    public_key: String,
    hr_key: String,
}

fn key_dir() -> std::path::PathBuf {
    std::env::temp_dir()
        .join(format!("rag-rs-api-test-{}", std::process::id()))
        .join(format!("{:?}", std::thread::current().id()).replace(['(', ')'], ""))
        .join("keys.json")
}

async fn api_with(llm_url: &str, tweak: impl FnOnce(&mut AppState)) -> TestApi {
    let path = key_dir();
    let _ = std::fs::remove_file(&path);
    let public_key = rag_api::auth::add_key(&path, "pat", &["public".into()], None).unwrap();
    let hr_key =
        rag_api::auth::add_key(&path, "hana", &["public".into(), "hr".into()], None).unwrap();
    let provider = OpenAiCompatible::new("mock", llm_url, None, "m").unwrap();
    let mut state = AppState {
        agent: Agent::new(
            Arc::new(provider),
            Arc::new(TwoDocs),
            AgentConfig::default(),
        ),
        keys: KeyStore::load(&path).unwrap(),
        limiter: RateLimiter::new(6000, 1000),
        concurrency: Arc::new(tokio::sync::Semaphore::new(8)),
        metrics: None,
        metrics_token: None,
        prices: Prices::default(),
    };
    tweak(&mut state);
    TestApi {
        url: spawn(router(Arc::new(state))).await,
        public_key,
        hr_key,
    }
}

async fn api_over(llm_url: &str) -> TestApi {
    api_with(llm_url, |_| {}).await
}

async fn ask(api: &TestApi, key: &str, question: &str) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("{}/query", api.url))
        .bearer_auth(key)
        .json(&serde_json::json!({ "question": question }))
        .send()
        .await
        .unwrap()
}

fn chunk(content: &str) -> String {
    format!(
        "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":{}}},\"finish_reason\":null}}]}}\n\n",
        serde_json::to_string(content).unwrap()
    )
}

fn sse_llm(text_chunks: &[&str]) -> Router {
    let mut body = String::new();
    for c in text_chunks {
        body.push_str(&chunk(c));
    }
    body.push_str("data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n");
    Router::new().route(
        "/chat/completions",
        post(move || {
            let body = body.clone();
            async move { ([("content-type", "text/event-stream")], body) }
        }),
    )
}

fn event_names(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|l| l.strip_prefix("event: "))
        .collect()
}

#[tokio::test]
async fn group_changes_and_removal_apply_to_the_next_request_without_a_restart() {
    let llm = spawn(sse_llm(&["Noted [1]."])).await;
    let api = api_over(&llm).await;
    let answer = || async {
        let resp = ask(&api, &api.hr_key, "what does the CEO earn").await;
        (resp.status().as_u16(), resp.text().await.unwrap())
    };
    let (status, text) = answer().await;
    assert!(status == 200 && text.contains("salaries.md"), "{text}");

    let path = key_dir();
    assert!(rag_api::auth::set_groups(&path, "hana", &["public".into()]).unwrap());
    let (status, text) = answer().await;
    assert_eq!(status, 200);
    assert!(
        !text.contains("salaries.md"),
        "removed group still read: {text}"
    );

    assert!(rag_api::auth::remove_key(&path, "hana").unwrap());
    assert_eq!(answer().await.0, 401);
}

struct StoreDown;

impl Search for StoreDown {
    fn search<'a>(&'a self, _: &'a Query) -> BoxFuture<'a, Result<Vec<Hit>, SearchError>> {
        Box::pin(async { Err(SearchError("connect to qdrant-host:6334 refused".into())) })
    }
}

#[tokio::test]
async fn a_backend_that_is_down_ends_the_stream_with_a_generic_error() {
    // The model backend is down: nothing listens on port 9.
    let api = api_over("http://127.0.0.1:9").await;
    let text = ask(&api, &api.public_key, "refunds?")
        .await
        .text()
        .await
        .unwrap();
    assert!(text.contains("the language model backend failed"), "{text}");
    assert!(
        !text.contains("127.0.0.1"),
        "upstream address leaked: {text}"
    );

    // The index is down.
    let api = api_with("http://127.0.0.1:9", |state| {
        let provider = OpenAiCompatible::new("mock", "http://127.0.0.1:9", None, "m").unwrap();
        state.agent = Agent::new(
            Arc::new(provider),
            Arc::new(StoreDown),
            AgentConfig::default(),
        );
    })
    .await;
    let text = ask(&api, &api.public_key, "refunds?")
        .await
        .text()
        .await
        .unwrap();
    assert!(text.contains("retrieval failed"), "{text}");
    assert!(
        !text.contains("qdrant-host"),
        "store address leaked: {text}"
    );
}

#[tokio::test]
async fn streams_a_cited_answer_over_sse() {
    let llm = spawn(sse_llm(&["Refunds take 14 days ", "[1]."])).await;
    let api = api_over(&llm).await;
    let resp = ask(&api, &api.public_key, "How long do refunds take?").await;
    assert_eq!(resp.status(), 200);
    assert!(
        resp.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    let text = resp.text().await.unwrap();
    let names = event_names(&text);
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
async fn a_caller_without_the_group_never_gets_the_chunk_even_if_the_model_cites_it() {
    // The model (mock) cites [2], which would be salaries.md for an hr caller.
    let llm = spawn(sse_llm(&["Everyone is paid fairly [1][2]."])).await;
    let api = api_over(&llm).await;

    let text = ask(&api, &api.public_key, "what does the CEO earn")
        .await
        .text()
        .await
        .unwrap();
    assert!(
        !text.contains("salaries.md"),
        "restricted source leaked: {text}"
    );
    assert!(
        !text.contains("1,000,000"),
        "restricted text leaked: {text}"
    );
    let citations = text
        .lines()
        .skip_while(|l| *l != "event: citations")
        .nth(1)
        .unwrap();
    assert!(citations.contains("\"invalid_markers\":1"), "{citations}");

    // The same question with the group does see (and may cite) it.
    let text = ask(&api, &api.hr_key, "what does the CEO earn")
        .await
        .text()
        .await
        .unwrap();
    assert!(text.contains("salaries.md"), "{text}");
}

#[tokio::test]
async fn rejects_missing_wrong_and_malformed_credentials() {
    let api = api_over("http://127.0.0.1:9").await;
    let c = reqwest::Client::new();
    let body = serde_json::json!({"question": "hi"});

    let none = c
        .post(format!("{}/query", api.url))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(none.status(), 401);
    assert_eq!(none.headers()["www-authenticate"], "Bearer");
    assert_eq!(ask(&api, "rrk_not_a_key", "hi").await.status(), 401);
    // Groups can no longer be claimed by the caller.
    let spoof = c
        .post(format!("{}/query", api.url))
        .header("x-rag-groups", "public,hr")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(spoof.status(), 401);
    let basic = c
        .post(format!("{}/query", api.url))
        .header("authorization", format!("Basic {}", api.public_key))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(basic.status(), 401);
}

#[tokio::test]
async fn validates_bodies_and_limits_size() {
    let api = api_over("http://127.0.0.1:9").await;
    let post = |body: serde_json::Value| {
        reqwest::Client::new()
            .post(format!("{}/query", api.url))
            .bearer_auth(&api.public_key)
            .json(&body)
            .send()
    };
    assert_eq!(
        post(serde_json::json!({"question": "  "}))
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        post(serde_json::json!({"question": "x", "extra": 1}))
            .await
            .unwrap()
            .status(),
        422
    );
    assert_eq!(
        post(serde_json::json!({"question": "x".repeat(3000)}))
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        post(serde_json::json!({"question": "x".repeat(20_000)}))
            .await
            .unwrap()
            .status(),
        413
    );
    let health = reqwest::get(format!("{}/health", api.url)).await.unwrap();
    assert_eq!(health.text().await.unwrap(), "ok");
}

#[tokio::test]
async fn rate_limits_per_key_with_retry_after() {
    let llm = spawn(sse_llm(&["ok"])).await;
    let api = api_with(&llm, |s| s.limiter = RateLimiter::new(1, 2)).await;
    assert_eq!(ask(&api, &api.public_key, "a").await.status(), 200);
    assert_eq!(ask(&api, &api.public_key, "b").await.status(), 200);
    let limited = ask(&api, &api.public_key, "c").await;
    assert_eq!(limited.status(), 429);
    assert!(limited.headers().contains_key("retry-after"));
    // Another caller has its own bucket.
    assert_eq!(ask(&api, &api.hr_key, "d").await.status(), 200);
}

#[tokio::test]
async fn busy_server_answers_503_and_frees_the_slot_after_disconnect() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _guard = metrics::set_default_local_recorder(&recorder);
    let stop = Arc::new(AtomicBool::new(false));
    let llm = spawn(hanging_llm(stop.clone())).await;
    let api = api_with(&llm, |s| {
        s.concurrency = Arc::new(tokio::sync::Semaphore::new(1))
    })
    .await;

    let first = ask(&api, &api.public_key, "one").await;
    let mut body = first.bytes_stream();
    body.next().await.unwrap().unwrap(); // the slot is now held
    assert_eq!(ask(&api, &api.hr_key, "two").await.status(), 503);
    let m = handle.render();
    assert_eq!(series(&m, "rag_busy_rejected_total", &[]), Some(1), "{m}");

    drop(body);
    let mut freed = false;
    for _ in 0..50 {
        if ask(&api, &api.hr_key, "three").await.status() == 200 {
            freed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        freed,
        "the concurrency slot was not released after the client left"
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
    let text = ask(&api, &api.public_key, "hi").await.text().await.unwrap();
    assert!(text.contains("event: error"), "{text}");
    assert!(
        !text.contains("secret-detail"),
        "upstream body must not reach the client: {text}"
    );
}

#[tokio::test]
async fn metrics_endpoint_needs_its_own_token() {
    let llm = spawn(sse_llm(&["ok [1]"])).await;
    let handle = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let render = handle.handle();
    metrics::set_global_recorder(handle).ok();
    let api = api_with(&llm, |s| {
        s.metrics = Some(render);
        s.metrics_token = Some("scrape-me".into());
    })
    .await;
    ask(&api, &api.public_key, "q").await.text().await.unwrap();

    let c = reqwest::Client::new();
    let url = format!("{}/metrics", api.url);
    assert_eq!(c.get(&url).send().await.unwrap().status(), 401);
    // An API key is not the metrics token.
    assert_eq!(
        c.get(&url)
            .bearer_auth(&api.public_key)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let ok = c.get(&url).bearer_auth("scrape-me").send().await.unwrap();
    assert_eq!(ok.status(), 200);
    let text = ok.text().await.unwrap();
    assert!(text.contains("rag_requests_total"), "{text}");
    assert!(
        text.contains("rag_llm_tokens_total") || text.contains("rag_request_seconds"),
        "{text}"
    );
}

#[tokio::test]
async fn metrics_endpoint_is_off_without_a_token() {
    let api = api_over("http://127.0.0.1:9").await;
    assert_eq!(
        reqwest::get(format!("{}/metrics", api.url))
            .await
            .unwrap()
            .status(),
        404
    );
}

struct DropFlag(Arc<AtomicBool>);
impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// A model that sends one token and then never finishes; `flag` is set when its stream drops.
fn hanging_llm(flag: Arc<AtomicBool>) -> Router {
    Router::new().route(
        "/chat/completions",
        post(move || {
            let guard = DropFlag(flag.clone());
            async move {
                let first = Bytes::from(chunk("Refunds "));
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
    )
}

/// The done-when criterion: killing the client stops the LLM call.
#[tokio::test]
async fn client_disconnect_cancels_the_upstream_llm_request() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _guard = metrics::set_default_local_recorder(&recorder);
    let llm_stopped = Arc::new(AtomicBool::new(false));
    let llm = spawn(hanging_llm(llm_stopped.clone())).await;
    let api = api_with(&llm, |s| {
        s.prices = rag_api::Prices {
            input_per_million_usd: 1.0,
            output_per_million_usd: 2.0,
        }
    })
    .await;

    let resp = ask(&api, &api.public_key, "refunds").await;
    let mut body = resp.bytes_stream();
    let mut seen = String::new();
    while !seen.contains("event: token") {
        let b = body.next().await.expect("stream ended early").unwrap();
        seen.push_str(&String::from_utf8_lossy(&b));
    }
    assert!(
        !llm_stopped.load(Ordering::SeqCst),
        "LLM call should still be running"
    );

    drop(body);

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

    // What was sent and received is still accounted for, labelled as an estimate.
    let m = handle.render();
    let cancelled = r#"source="estimated_cancelled""#;
    let tokens = "rag_llm_tokens_total";
    assert_eq!(
        series(&m, tokens, &[r#"kind="completion""#, cancelled]),
        Some(2),
        "{m}"
    );
    let prompt = series(&m, tokens, &[r#"kind="prompt""#, cancelled]).unwrap_or(0);
    assert!(prompt > 0, "{m}");
    assert_eq!(
        series(&m, "rag_llm_cost_microusd_total", &[cancelled]),
        Some(prompt + 4),
        "{m}"
    );
    assert!(!m.contains(r#"source="provider""#), "{m}");
}

/// The value of one series in a Prometheus rendering, labels in any order.
fn series(rendered: &str, name: &str, labels: &[&str]) -> Option<u64> {
    rendered
        .lines()
        .filter(|l| l.split(['{', ' ']).next() == Some(name))
        .find(|l| labels.iter().all(|label| l.contains(label)))
        .and_then(|l| l.rsplit(' ').next()?.parse().ok())
}

/// A model that sends one token and then breaks the connection.
fn failing_llm() -> Router {
    Router::new().route(
        "/chat/completions",
        post(|| async {
            let body =
                stream::once(async { Ok::<_, std::io::Error>(Bytes::from(chunk("Refunds "))) })
                    .chain(stream::once(async {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        Err(std::io::Error::other("connection reset"))
                    }));
            (
                [("content-type", "text/event-stream")],
                Body::from_stream(body),
            )
        }),
    )
}

#[tokio::test]
async fn a_stream_that_fails_after_some_text_is_counted_as_an_estimate() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    // The test runtime has one thread, so the server's tasks record here too.
    let _guard = metrics::set_default_local_recorder(&recorder);
    let llm = spawn(failing_llm()).await;
    let api = api_over(&llm).await;

    let body = ask(&api, &api.public_key, "refunds")
        .await
        .text()
        .await
        .unwrap();
    assert!(event_names(&body).contains(&"error"), "{body}");

    let m = handle.render();
    let error = r#"source="estimated_error""#;
    let tokens = "rag_llm_tokens_total";
    assert_eq!(
        series(&m, tokens, &[r#"kind="completion""#, error]),
        Some(2),
        "{m}"
    );
    assert!(
        series(&m, tokens, &[r#"kind="prompt""#, error]) > Some(0),
        "{m}"
    );
    assert!(!m.contains(r#"source="provider""#), "{m}");
}
