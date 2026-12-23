//! Agent behaviour with a scripted model and a fake search.

use futures::StreamExt;
use futures::future::BoxFuture;
use futures::stream;
use rag_agent::{Agent, AgentConfig, AgentError, AgentEvent, Search, SearchError, StopReason};
use rag_core::{ChunkId, DocumentId, Hit, Principal, Query};
use rag_llm::{
    ChatRequest, Event, EventStream, FinishReason, LlmError, Provider, Role, ToolCall, Usage,
};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn hit(source: &str, text: &str) -> Hit {
    let doc_id = DocumentId::from_source(source);
    Hit {
        chunk_id: ChunkId::new(doc_id, 0),
        doc_id,
        source: source.into(),
        title: None,
        section: None,
        page: None,
        page_end: None,
        version: None,
        modified: None,
        text: text.into(),
        score: 1.0,
    }
}

/// Returns a fixed list of hits per query text and records every query it saw.
struct FakeSearch {
    by_query: Vec<(&'static str, Vec<Hit>)>,
    seen: Mutex<Vec<Query>>,
}

impl FakeSearch {
    fn new(by_query: Vec<(&'static str, Vec<Hit>)>) -> Arc<Self> {
        Arc::new(Self {
            by_query,
            seen: Mutex::default(),
        })
    }
}

impl Search for FakeSearch {
    fn search<'a>(&'a self, query: &'a Query) -> BoxFuture<'a, Result<Vec<Hit>, SearchError>> {
        self.seen.lock().unwrap().push(query.clone());
        let hits = self
            .by_query
            .iter()
            .find(|(q, _)| *q == query.text)
            .map(|(_, h)| h.clone())
            .unwrap_or_default();
        Box::pin(async move { Ok(hits) })
    }
}

/// Plays one scripted reply per call and records the requests.
struct Script {
    replies: Mutex<Vec<Vec<Event>>>,
    requests: Mutex<Vec<ChatRequest>>,
}

impl Script {
    fn new(replies: Vec<Vec<Event>>) -> Arc<Self> {
        Arc::new(Self {
            replies: Mutex::new(replies.into_iter().rev().collect()),
            requests: Mutex::default(),
        })
    }
}

impl Provider for Script {
    fn name(&self) -> &str {
        "script"
    }
    fn stream(&self, request: ChatRequest) -> BoxFuture<'_, Result<EventStream, LlmError>> {
        self.requests.lock().unwrap().push(request);
        let events = self
            .replies
            .lock()
            .unwrap()
            .pop()
            .expect("no scripted reply left");
        Box::pin(
            async move { Ok(Box::pin(stream::iter(events.into_iter().map(Ok))) as EventStream) },
        )
    }
}

fn text(s: &str) -> Event {
    Event::Text(s.into())
}

fn done(finish: FinishReason, completion: u32) -> Event {
    Event::Done {
        finish,
        usage: Some(Usage {
            prompt_tokens: 10,
            completion_tokens: completion,
        }),
    }
}

fn tool(id: &str, name: &str, args: serde_json::Value) -> Event {
    Event::ToolCall(ToolCall {
        id: id.into(),
        name: name.into(),
        arguments: args,
        extra: None,
    })
}

fn who() -> Principal {
    Principal {
        id: "u".into(),
        groups: vec!["public".into()],
    }
}

async fn run(agent: &Agent, q: &str) -> Vec<Result<AgentEvent, AgentError>> {
    agent.run(q.into(), who()).collect().await
}

/// The events a caller shows; the accounting events have a test of their own.
fn ok(events: Vec<Result<AgentEvent, AgentError>>) -> Vec<AgentEvent> {
    events
        .into_iter()
        .map(|e| e.unwrap())
        .filter(|e| !accounting(e))
        .collect()
}

fn accounting(e: &AgentEvent) -> bool {
    matches!(
        e,
        AgentEvent::ModelCall { .. } | AgentEvent::ModelReply { .. }
    )
}

#[tokio::test]
async fn every_model_request_is_announced_and_its_usage_reported() {
    let script = Script::new(vec![vec![text("Done."), done(FinishReason::Stop, 20)]]);
    let agent = Agent::new(script, FakeSearch::new(vec![]), AgentConfig::default());
    let events: Vec<AgentEvent> = run(&agent, "q")
        .await
        .into_iter()
        .map(|e| e.unwrap())
        .filter(accounting)
        .collect();
    assert!(matches!(
        events[0],
        AgentEvent::ModelCall { prompt_estimate } if prompt_estimate > 0
    ));
    assert!(matches!(
        events[1],
        AgentEvent::ModelReply { usage: Some(u), completion_estimate: 2 } if u.completion_tokens == 20
    ));
    assert_eq!(events.len(), 2);
}

#[tokio::test]
async fn answers_with_validated_citations_only() {
    let search = FakeSearch::new(vec![(
        "refunds?",
        vec![
            hit("policy.md", "Refunds take 14 days."),
            hit("faq.md", "Contact support."),
        ],
    )]);
    let model = Script::new(vec![vec![
        text("Refunds take 14 days [1]. "),
        text("Also see [2] and a made-up one [9]."),
        done(FinishReason::Stop, 20),
    ]]);
    let agent = Agent::new(model.clone(), search.clone(), AgentConfig::default());
    let events = ok(run(&agent, "refunds?").await);

    assert!(matches!(&events[0], AgentEvent::Sources(s) if s.len() == 2 && s[0].n == 1));
    let streamed: String = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Token(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert!(streamed.starts_with("Refunds take 14 days [1]."));
    match &events[events.len() - 2] {
        AgentEvent::Citations {
            sources,
            invalid_markers,
        } => {
            assert_eq!(
                sources
                    .iter()
                    .map(|s| s.citation.source.as_str())
                    .collect::<Vec<_>>(),
                vec!["policy.md", "faq.md"]
            );
            assert_eq!(*invalid_markers, 1, "[9] must not become a citation");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        events.last().unwrap(),
        AgentEvent::Done { stop: StopReason::Answered, steps: 1, usage } if usage.completion_tokens == 20
    ));

    let req = &model.requests.lock().unwrap()[0];
    assert_eq!(req.messages[0].role, Role::System);
    assert!(
        req.messages[1]
            .content
            .contains("<source id=\"1\" file=\"policy.md\">")
    );
    assert_eq!(req.tools.len(), 1);
    assert_eq!(search.seen.lock().unwrap()[0].principal, who());
}

#[tokio::test]
async fn model_can_search_again_and_the_principal_carries_over() {
    let search = FakeSearch::new(vec![
        ("q", vec![hit("a.md", "alpha")]),
        ("deeper", vec![hit("b.md", "beta"), hit("a.md", "alpha")]),
    ]);
    let model = Script::new(vec![
        vec![
            tool("c1", "search_documents", json!({"query": "deeper"})),
            done(FinishReason::ToolCalls, 5),
        ],
        vec![text("Found [2]."), done(FinishReason::Stop, 4)],
    ]);
    let agent = Agent::new(model.clone(), search.clone(), AgentConfig::default());
    let events = ok(run(&agent, "q").await);

    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentEvent::ToolCall { query } if query == "deeper"))
    );
    // The repeated chunk keeps number 1; only b.md is new, as number 2.
    let second = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Sources(s) => Some(s),
            _ => None,
        })
        .nth(1)
        .unwrap();
    assert_eq!((second.len(), second[0].n), (1, 2));
    assert!(matches!(
        events.last().unwrap(),
        AgentEvent::Done {
            stop: StopReason::Answered,
            steps: 2,
            ..
        }
    ));
    let seen = search.seen.lock().unwrap();
    assert!(
        seen.iter().all(|q| q.principal == who()),
        "tool searches must keep the caller's groups"
    );
    let second_req = &model.requests.lock().unwrap()[1];
    assert_eq!(second_req.messages.last().unwrap().role, Role::Tool);
    assert!(second_req.messages.last().unwrap().content.contains("beta"));
}

#[tokio::test]
async fn step_limit_withholds_tools_on_the_last_step() {
    let search = FakeSearch::new(vec![("q", vec![hit("a.md", "alpha")])]);
    let call = |id: &str| {
        vec![
            tool(id, "search_documents", json!({"query": "x"})),
            done(FinishReason::ToolCalls, 3),
        ]
    };
    let model = Script::new(vec![call("1"), call("2")]);
    let config = AgentConfig {
        max_steps: 2,
        ..AgentConfig::default()
    };
    let agent = Agent::new(model.clone(), search, config);
    let events = ok(run(&agent, "q").await);
    let reqs = model.requests.lock().unwrap();
    assert_eq!(reqs.len(), 2, "never more model calls than max_steps");
    assert_eq!(reqs[0].tools.len(), 1);
    assert!(reqs[1].tools.is_empty(), "last step must not offer tools");
    assert!(matches!(
        events.last().unwrap(),
        AgentEvent::Done {
            stop: StopReason::MaxSteps,
            steps: 2,
            ..
        }
    ));
}

#[tokio::test]
async fn a_model_that_keeps_searching_still_gives_a_non_empty_answer() {
    let search = FakeSearch::new(vec![("q", vec![hit("a.md", "alpha")])]);
    let call = |id: &str| {
        vec![
            tool(id, "search_documents", json!({"query": "x"})),
            done(FinishReason::ToolCalls, 3),
        ]
    };
    // Asks for a search on every step, including the last one with no tools offered.
    let model = Script::new(vec![call("1"), call("2"), call("3")]);
    let agent = Agent::new(model.clone(), search, AgentConfig::default());
    let events = ok(run(&agent, "q").await);
    let answer: String = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Token(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert!(!answer.trim().is_empty(), "the answer must never be empty");
    assert!(answer.contains("could not find"));
    let reqs = model.requests.lock().unwrap();
    let last = reqs.last().unwrap();
    assert!(last.tools.is_empty());
    let final_msg = last.messages.last().unwrap();
    assert!(matches!(final_msg.role, Role::User));
    assert!(final_msg.content.contains("Answer now"));
    assert!(matches!(
        events.last().unwrap(),
        AgentEvent::Done {
            stop: StopReason::MaxSteps,
            ..
        }
    ));
}

#[tokio::test]
async fn invalid_and_unknown_tool_calls_are_reported_to_the_model_not_run() {
    let search = FakeSearch::new(vec![("q", vec![hit("a.md", "alpha")])]);
    let model = Script::new(vec![
        vec![
            tool("1", "delete_everything", json!({})),
            tool("2", "search_documents", json!({"query": 42})),
            done(FinishReason::ToolCalls, 3),
        ],
        vec![text("done"), done(FinishReason::Stop, 1)],
    ]);
    let agent = Agent::new(model.clone(), search.clone(), AgentConfig::default());
    let events = ok(run(&agent, "q").await);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, AgentEvent::ToolCall { .. }))
    );
    assert_eq!(
        search.seen.lock().unwrap().len(),
        1,
        "only the initial search ran"
    );
    let msgs = &model.requests.lock().unwrap()[1].messages;
    let tool_msgs: Vec<_> = msgs.iter().filter(|m| m.role == Role::Tool).collect();
    assert_eq!(tool_msgs.len(), 2);
    assert!(tool_msgs[0].content.contains("unknown tool"));
    assert!(tool_msgs[1].content.contains("invalid arguments"));
}

#[tokio::test]
async fn token_budget_stops_the_loop() {
    let search = FakeSearch::new(vec![("q", vec![hit("a.md", "alpha")])]);
    let model = Script::new(vec![vec![
        tool("1", "search_documents", json!({"query": "x"})),
        done(FinishReason::ToolCalls, 500),
    ]]);
    let config = AgentConfig {
        max_total_tokens: 400,
        ..AgentConfig::default()
    };
    let agent = Agent::new(model.clone(), search, config);
    let events = ok(run(&agent, "q").await);
    assert_eq!(model.requests.lock().unwrap().len(), 1);
    assert!(matches!(
        events.last().unwrap(),
        AgentEvent::Done {
            stop: StopReason::MaxTokens,
            ..
        }
    ));
}

#[tokio::test]
async fn truncated_answer_is_marked() {
    let search = FakeSearch::new(vec![("q", vec![hit("a.md", "alpha")])]);
    let model = Script::new(vec![vec![
        text("cut off"),
        done(FinishReason::Length, 1024),
    ]]);
    let agent = Agent::new(model, search, AgentConfig::default());
    let events = ok(run(&agent, "q").await);
    assert!(matches!(
        events.last().unwrap(),
        AgentEvent::Done {
            stop: StopReason::Truncated,
            ..
        }
    ));
}

#[tokio::test]
async fn no_hits_still_asks_the_model_and_reports_it() {
    let search = FakeSearch::new(vec![]);
    let model = Script::new(vec![vec![
        text("I could not find that."),
        done(FinishReason::Stop, 5),
    ]]);
    let agent = Agent::new(model.clone(), search, AgentConfig::default());
    let events = ok(run(&agent, "q").await);
    assert!(!events.iter().any(|e| matches!(e, AgentEvent::Sources(_))));
    assert!(
        model.requests.lock().unwrap()[0].messages[1]
            .content
            .contains("no passages")
    );
}

#[tokio::test]
async fn llm_errors_surface_as_errors() {
    struct Failing;
    impl Provider for Failing {
        fn name(&self) -> &str {
            "failing"
        }
        fn stream(&self, _: ChatRequest) -> BoxFuture<'_, Result<EventStream, LlmError>> {
            Box::pin(async { Err(LlmError::NotConfigured("nope".into())) })
        }
    }
    let agent = Agent::new(
        Arc::new(Failing),
        FakeSearch::new(vec![]),
        AgentConfig::default(),
    );
    let events = run(&agent, "q").await;
    assert!(matches!(events.last().unwrap(), Err(AgentError::Llm(_))));
}

/// A model that never finishes and records when its stream is dropped.
struct Hanging {
    dropped: Arc<AtomicBool>,
}

struct DropFlag(Arc<AtomicBool>);
impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl Provider for Hanging {
    fn name(&self) -> &str {
        "hanging"
    }
    fn stream(&self, _: ChatRequest) -> BoxFuture<'_, Result<EventStream, LlmError>> {
        let flag = DropFlag(self.dropped.clone());
        Box::pin(async move {
            let s = async_stream::stream! {
                let _flag = flag;
                yield Ok(Event::Text("start".into()));
                futures::future::pending::<()>().await;
            };
            Ok(Box::pin(s) as EventStream)
        })
    }
}

#[tokio::test]
async fn dropping_the_agent_stream_drops_the_model_stream() {
    let dropped = Arc::new(AtomicBool::new(false));
    let agent = Agent::new(
        Arc::new(Hanging {
            dropped: dropped.clone(),
        }),
        FakeSearch::new(vec![]),
        AgentConfig::default(),
    );
    let mut s = agent.run("q".into(), who());
    let mut next = s.next().await.unwrap().unwrap();
    while accounting(&next) {
        next = s.next().await.unwrap().unwrap();
    }
    assert!(matches!(next, AgentEvent::Token(_)));
    assert!(!dropped.load(Ordering::SeqCst));
    drop(s);
    assert!(
        dropped.load(Ordering::SeqCst),
        "model stream must be dropped with the agent stream"
    );
}

#[tokio::test]
async fn wall_clock_limit_ends_a_stalled_model() {
    let agent = Agent::new(
        Arc::new(Hanging {
            dropped: Arc::default(),
        }),
        FakeSearch::new(vec![]),
        AgentConfig {
            max_duration: Duration::from_millis(150),
            ..AgentConfig::default()
        },
    );
    let events = ok(run(&agent, "q").await);
    assert!(matches!(
        events.last().unwrap(),
        AgentEvent::Done {
            stop: StopReason::Timeout,
            ..
        }
    ));
}
