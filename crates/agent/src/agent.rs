use crate::citations::extract_citations;
use crate::context::{Context, SYSTEM_PROMPT, Source, estimate_tokens};
use crate::search::{Search, SearchError};
use crate::tools::{ToolInvocation, tool_specs};
use futures::StreamExt;
use futures::stream::BoxStream;
use rag_core::telemetry::timed;
use rag_core::{Principal, Query};
use rag_llm::{ChatRequest, Event, FinishReason, LlmError, Message, Provider, ToolCall, Usage};
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

/// Tool calls honoured per model turn; any extra ones get an error result.
const MAX_TOOL_CALLS_PER_STEP: usize = 2;

#[derive(Debug, Clone)]
pub struct AgentConfig {
    /// Model calls per question, including the final one that must answer.
    pub max_steps: usize,
    /// Wall-clock limit per question.
    pub max_duration: Duration,
    /// `max_tokens` sent with every model call.
    pub max_output_tokens: u32,
    /// Completion tokens allowed over the whole question.
    pub max_total_tokens: u32,
    /// Token budget for retrieved text in the prompt.
    pub context_token_budget: usize,
    /// Chunks requested per search.
    pub top_k: usize,
    pub temperature: f32,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            max_steps: 3,
            max_duration: Duration::from_secs(90),
            max_output_tokens: 1024,
            max_total_tokens: 4096,
            context_token_budget: 3000,
            top_k: 6,
            temperature: 0.1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// The model finished its answer.
    Answered,
    /// The model was still calling tools on the last allowed step.
    MaxSteps,
    /// The completion-token budget ran out.
    MaxTokens,
    /// The wall-clock limit passed.
    Timeout,
    /// The model hit the per-call token limit mid-answer.
    Truncated,
}

/// What the caller sees while a question is processed.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentEvent {
    /// Sources newly added to the prompt, numbered for `[n]` citations.
    Sources(Vec<Source>),
    /// The model asked to search again.
    ToolCall { query: String },
    /// A piece of the answer text.
    Token(String),
    /// The sources the answer actually cites. `invalid_markers` counts `[n]` markers that
    /// matched no provided source and were dropped.
    Citations {
        sources: Vec<Source>,
        invalid_markers: usize,
    },
    Done {
        stop: StopReason,
        steps: usize,
        usage: Usage,
    },
    /// A request is about to go to the model. For accounting: if the stream ends before the
    /// matching `ModelReply`, this estimate is all that is known about what was sent.
    ModelCall { prompt_estimate: u32 },
    /// The model finished that request. `usage` is what the provider reported, if it did.
    ModelReply {
        usage: Option<Usage>,
        completion_estimate: u32,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error("retrieval failed: {0}")]
    Search(#[from] SearchError),
    #[error("language model failed: {0}")]
    Llm(#[from] LlmError),
}

#[derive(Clone)]
pub struct Agent {
    provider: Arc<dyn Provider>,
    search: Arc<dyn Search>,
    config: AgentConfig,
}

impl Agent {
    pub fn new(provider: Arc<dyn Provider>, search: Arc<dyn Search>, config: AgentConfig) -> Self {
        Self {
            provider,
            search,
            config,
        }
    }

    /// Answers `question` as `principal`. Dropping the returned stream stops everything,
    /// including the in-flight request to the model.
    pub fn run(
        &self,
        question: String,
        principal: Principal,
    ) -> BoxStream<'static, Result<AgentEvent, AgentError>> {
        let Agent {
            provider,
            search,
            config,
        } = self.clone();
        let stream = async_stream::try_stream! {
            let deadline = Instant::now() + config.max_duration;
            let mut context = Context::new(config.context_token_budget);
            let mut usage = Usage::default();
            let mut answer = String::new();
            let mut stop = StopReason::MaxSteps;
            let mut steps = 0;

            let query = Query { text: question.clone(), top_k: config.top_k, principal: principal.clone() };
            let hits = match timeout_at(deadline, timed("search", search.search(&query))).await {
                Ok(result) => result?,
                Err(_) => Vec::new(),
            };
            let (block, added) = context.add(&hits);
            if !added.is_empty() {
                yield AgentEvent::Sources(added);
            }
            let mut messages = vec![
                Message::system(SYSTEM_PROMPT),
                Message::user(initial_prompt(&block, &question)),
            ];

            'steps: while steps < config.max_steps {
                steps += 1;
                let last_step = steps == config.max_steps;
                let mut request_messages = messages.clone();
                if last_step {
                    request_messages.push(Message::user(FINAL_STEP_INSTRUCTION));
                }
                let request = ChatRequest {
                    messages: request_messages,
                    // The final step cannot ask for more context, so it has to answer.
                    tools: if last_step { Vec::new() } else { tool_specs() },
                    max_tokens: config.max_output_tokens,
                    temperature: config.temperature,
                };
                yield AgentEvent::ModelCall { prompt_estimate: estimate_request(&request) };
                let mut events = match timeout_at(deadline, timed("llm_connect", provider.stream(request))).await {
                    Ok(result) => result?,
                    Err(_) => { stop = StopReason::Timeout; break 'steps; }
                };

                let mut step_text = String::new();
                let mut calls: Vec<ToolCall> = Vec::new();
                let mut finish = FinishReason::Stop;
                let mut step_usage = None;
                loop {
                    let next = match timeout_at(deadline, events.next()).await {
                        Ok(next) => next,
                        Err(_) => { stop = StopReason::Timeout; break 'steps; }
                    };
                    match next {
                        None => break,
                        Some(Err(e)) => Err(AgentError::Llm(e))?,
                        Some(Ok(Event::Text(t))) => {
                            step_text.push_str(&t);
                            answer.push_str(&t);
                            yield AgentEvent::Token(t);
                        }
                        Some(Ok(Event::ToolCall(call))) => calls.push(call),
                        Some(Ok(Event::Done { finish: f, usage: u })) => {
                            finish = f;
                            step_usage = u;
                            break;
                        }
                    }
                }
                drop(events);
                yield AgentEvent::ModelReply {
                    usage: step_usage,
                    completion_estimate: estimate_tokens(&step_text) as u32,
                };

                let completion = step_usage
                    .map(|u| u.completion_tokens)
                    .unwrap_or_else(|| estimate_tokens(&step_text) as u32);
                usage.completion_tokens += completion;
                usage.prompt_tokens += step_usage.map_or(0, |u| u.prompt_tokens);

                if last_step && answer.trim().is_empty() {
                    // A model that ignores the missing tools must still not return nothing.
                    answer.push_str(NO_ANSWER_TEXT);
                    yield AgentEvent::Token(NO_ANSWER_TEXT.to_owned());
                }
                if calls.is_empty() || last_step {
                    stop = match finish {
                        FinishReason::Length => StopReason::Truncated,
                        _ if !calls.is_empty() => StopReason::MaxSteps,
                        _ => StopReason::Answered,
                    };
                    break 'steps;
                }
                if usage.completion_tokens >= config.max_total_tokens {
                    stop = StopReason::MaxTokens;
                    break 'steps;
                }

                messages.push(Message::assistant(step_text, calls.clone()));
                for (i, call) in calls.iter().enumerate() {
                    let result = if i >= MAX_TOOL_CALLS_PER_STEP {
                        "error: too many tool calls in one turn; call was not run".to_owned()
                    } else {
                        match ToolInvocation::parse(&call.name, &call.arguments) {
                            Err(e) => format!("error: {e}"),
                            Ok(ToolInvocation::SearchDocuments(args)) => {
                                yield AgentEvent::ToolCall { query: args.query.clone() };
                                let q = Query { text: args.query, top_k: config.top_k, principal: principal.clone() };
                                match timeout_at(deadline, timed("search", search.search(&q))).await {
                                    Err(_) => { stop = StopReason::Timeout; break 'steps; }
                                    Ok(found) => {
                                        let (block, added) = context.add(&found?);
                                        if added.is_empty() {
                                            "No new relevant passages were found.".to_owned()
                                        } else {
                                            yield AgentEvent::Sources(added);
                                            block
                                        }
                                    }
                                }
                            }
                        }
                    };
                    messages.push(Message::tool_result(call, result));
                }
            }

            let (numbers, invalid_markers) = extract_citations(&answer, context.sources().len());
            let sources = numbers
                .into_iter()
                .filter_map(|n| context.sources().get(n - 1).cloned())
                .collect();
            yield AgentEvent::Citations { sources, invalid_markers };
            yield AgentEvent::Done { stop, steps, usage };
        };
        Box::pin(stream)
    }
}

/// Added after the conversation on the last allowed step, when no tool is offered.
const FINAL_STEP_INSTRUCTION: &str = "You cannot search any more. Answer now, in text, from the \
sources you already have, and cite them. If they do not answer the question, say that you could \
not find it in the available documents.";

/// Used only when the model returns no text on the last step.
const NO_ANSWER_TEXT: &str = "I could not find this in the available documents.";

/// The prompt size of a request, with the same estimator as the context budget.
fn estimate_request(request: &ChatRequest) -> u32 {
    let messages: usize = request
        .messages
        .iter()
        .map(|m| {
            let calls: usize = m
                .tool_calls
                .iter()
                .map(|c| estimate_tokens(&c.name) + estimate_tokens(&c.arguments.to_string()))
                .sum();
            estimate_tokens(&m.content) + calls
        })
        .sum();
    let tools: usize = request
        .tools
        .iter()
        .map(|t| {
            estimate_tokens(&t.name)
                + estimate_tokens(&t.description)
                + estimate_tokens(&t.parameters.to_string())
        })
        .sum();
    u32::try_from(messages + tools).unwrap_or(u32::MAX)
}

fn initial_prompt(block: &str, question: &str) -> String {
    let sources = if block.is_empty() {
        "(no passages were found for this question)\n".to_owned()
    } else {
        block.to_owned()
    };
    format!("<sources>\n{sources}</sources>\n\nQuestion: {question}")
}
