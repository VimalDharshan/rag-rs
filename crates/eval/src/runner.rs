use crate::EvalError;
use crate::golden::GoldenQuestion;
use crate::metrics::{
    QuestionOutcome, count_leaks, distinct_sources, first_relevant_rank, required_ranks,
};
use rag_core::{Principal, Query};
use rag_retrieval::{KeywordSearch, Mode, Retriever, VectorSearch};
use std::time::Instant;
use tracing::debug;

/// Chunks fetched per question. Ranks are then computed over the distinct documents among them.
pub const RETRIEVE_TOP_K: usize = 10;

/// Runs every question in one mode. One untimed warm-up query runs first so model loading and
/// connection setup do not count towards latency.
pub async fn run_mode<V, K>(
    retriever: &Retriever<V, K>,
    mode: Mode,
    questions: &[GoldenQuestion],
) -> Result<Vec<QuestionOutcome>, EvalError>
where
    V: VectorSearch,
    K: KeywordSearch + 'static,
{
    if let Some(first) = questions.first() {
        retriever.search(&query_for(first), mode).await?;
    }
    let mut outcomes = Vec::with_capacity(questions.len());
    for q in questions {
        let started = Instant::now();
        let hits = retriever.search(&query_for(q), mode).await?;
        let latency_ms = started.elapsed().as_secs_f64() * 1000.0;
        let ranked = distinct_sources(hits.iter().map(|h| h.source.as_str()));
        let rank = first_relevant_rank(&ranked, &q.expected_sources);
        let leaked = count_leaks(&ranked, &q.forbidden_sources);
        debug!(id = %q.id, mode = mode.name(), ?rank, leaked, "question done");
        outcomes.push(QuestionOutcome {
            id: q.id.clone(),
            category: q.category.clone(),
            answerable: !q.expected_sources.is_empty(),
            first_relevant_rank: rank,
            required_ranks: required_ranks(&ranked, &q.required_sources),
            leaked,
            latency_ms,
        });
    }
    Ok(outcomes)
}

fn query_for(q: &GoldenQuestion) -> Query {
    Query {
        text: q.question.clone(),
        top_k: RETRIEVE_TOP_K,
        principal: Principal {
            id: format!("eval:{}", q.id),
            groups: q.groups.clone(),
        },
    }
}
