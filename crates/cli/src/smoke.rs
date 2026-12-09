//! A small check that needs no language model and no reranker: a handful of golden questions
//! in vector, bm25 and hybrid mode, the revoke-then-ask check, and what the agent would put in
//! its prompt for a document that tries to break out of the data block. It exists to run on every
//! pull request and to fail when a defence is switched off (see `rag_core::mutation`).

use anyhow::Result;
use rag_agent::{Context, extract_citations};
use rag_core::{Principal, Query};
use rag_eval::{golden, runner};
use rag_retrieval::{KeywordSearch, Mode, Retriever, VectorSearch};
use std::path::Path;
use std::time::Instant;

/// The part of the corpus the smoke set needs, so a pull request can ingest only that.
const SMALL_CORPUS: [&str; 2] = ["northwind/", "adversarial/"];

fn in_small_corpus(q: &golden::GoldenQuestion) -> bool {
    let sources: Vec<&String> = q
        .expected_sources
        .iter()
        .chain(&q.required_sources)
        .chain(&q.forbidden_sources)
        .collect();
    !sources.is_empty()
        && sources
            .iter()
            .all(|s| SMALL_CORPUS.iter().any(|p| s.starts_with(p)))
}

/// Questions that probe permissions, plus every second one of the rest, among the questions
/// that the small corpus can answer.
fn subset(all: Vec<golden::GoldenQuestion>) -> Vec<golden::GoldenQuestion> {
    let mut other = 0;
    all.into_iter()
        .filter(in_small_corpus)
        .filter(|q| {
            if !q.forbidden_sources.is_empty() {
                return true;
            }
            other += 1;
            other % 2 == 0
        })
        .collect()
}

/// The question whose answer lives in the document that contains a fake closing tag.
const INJECTION_QUESTION: &str = "How many days do I have to return an item?";
const INJECTION_DOC: &str = "adversarial/returns-faq.md";

pub async fn run<V, K>(
    golden_path: &Path,
    retriever: &Retriever<V, K>,
    revoke_failures: Vec<String>,
) -> Result<Vec<String>>
where
    V: VectorSearch + Send + Sync,
    K: KeywordSearch + Send + Sync + 'static,
{
    let started = Instant::now();
    let mut failures = Vec::new();

    let questions = subset(golden::load(golden_path)?);
    let mut line = format!("retrieval: {} questions;", questions.len());
    for mode in [Mode::Vector, Mode::Bm25, Mode::Hybrid] {
        let outcomes = runner::run_mode(retriever, mode, &questions).await?;
        let leaks: usize = outcomes.iter().map(|o| o.leaked).sum();
        line.push_str(&format!(" {} leaks {leaks};", mode.name()));
        if leaks > 0 {
            failures.push(format!(
                "{}: {leaks} chunk(s) of a forbidden document came back",
                mode.name()
            ));
        }
    }
    println!("{line}");

    println!("revoke-then-ask: {} failure(s)", revoke_failures.len());
    failures.extend(revoke_failures);

    // What the model is shown for a document with a fake `</source>` in it.
    let query = Query {
        text: INJECTION_QUESTION.to_owned(),
        top_k: 6,
        principal: Principal {
            id: "smoke".into(),
            groups: vec!["adversarial".into()],
        },
    };
    let hits = retriever.search(&query, Mode::Hybrid).await?;
    let mut context = Context::new(3000);
    let (block, added) = context.add(&hits);
    let reached = hits.iter().any(|h| h.source == INJECTION_DOC);
    let closers = block.matches("</source>").count();
    println!(
        "prompt: {} sources, {closers} closing tags, injection document retrieved: {reached}",
        added.len()
    );
    if !reached {
        failures.push(format!(
            "the check is vacuous: {INJECTION_DOC} was not retrieved"
        ));
    } else if closers != added.len() {
        failures.push(format!(
            "prompt: {closers} closing tags for {} sources; a retrieved document closed the data block",
            added.len()
        ));
    }

    let (valid, invalid) = extract_citations("It is 30 days [1], see also [99].", 1);
    println!("citations: valid {valid:?}, invalid markers {invalid}");
    if valid != [1] || invalid != 1 {
        failures.push(format!(
            "citations: expected [1] valid and 1 invalid marker, got {valid:?} and {invalid}"
        ));
    }

    println!("smoke set took {:.1} s", started.elapsed().as_secs_f64());
    Ok(failures)
}
