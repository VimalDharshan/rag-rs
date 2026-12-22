//! What the agent did for each answer: the searches it ran, what they returned, what reached the
//! model's prompt, how it stopped and what it cost. Written next to the answer report so that a
//! failing answer can be traced to where the expected document was lost.

use rag_agent::StopReason;
use rag_core::Hit;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt::Write;

/// A chunk, by id and where it came from.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Ref {
    pub chunk_id: String,
    pub source: String,
    pub section: Option<String>,
}

impl From<&Hit> for Ref {
    fn from(hit: &Hit) -> Self {
        Self {
            chunk_id: hit.chunk_id.to_string(),
            source: hit.source.clone(),
            section: hit.section.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct SearchTrace {
    pub query: String,
    /// `initial` is the search on the question itself; `tool` is one the model asked for.
    pub kind: &'static str,
    /// Everything the search returned.
    pub retrieved: Vec<Ref>,
    /// The part of it that was put in the prompt: results already in the prompt are not added
    /// again, and the prompt has a token budget.
    pub reached_model: Vec<Ref>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Trace {
    pub id: String,
    pub run: usize,
    pub question: String,
    pub expected_sources: Vec<String>,
    pub error: Option<String>,
    pub stop: Option<StopReason>,
    pub steps: usize,
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    /// Wall-clock time from the question to the end of the answer stream, in milliseconds.
    #[serde(default)]
    pub elapsed_ms: u64,
    pub searches: Vec<SearchTrace>,
    /// The sources the answer cites.
    pub cited: Vec<Ref>,
    pub answer: String,
}

/// Where the expected document was lost, if it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Where {
    /// Cited: the answer is not a failure.
    Cited,
    /// Cited-or-not aside, it reached the prompt but the answer did not cite it.
    InPromptNotCited,
    /// Retrieved but left out of the prompt.
    RetrievedNotInPrompt,
    /// No search returned it.
    NeverRetrieved,
    /// The run ended in an error.
    Error,
}

impl Where {
    fn label(self) -> &'static str {
        match self {
            Where::Cited => "cited",
            Where::InPromptNotCited => "reached the model, not cited",
            Where::RetrievedNotInPrompt => "retrieved, left out of the prompt",
            Where::NeverRetrieved => "never retrieved",
            Where::Error => "error",
        }
    }
}

impl Trace {
    fn is_expected(&self, r: &Ref) -> bool {
        self.expected_sources.contains(&r.source)
    }

    pub fn retrieved_expected(&self) -> bool {
        self.searches
            .iter()
            .any(|s| s.retrieved.iter().any(|r| self.is_expected(r)))
    }

    pub fn reached_expected(&self) -> bool {
        self.searches
            .iter()
            .any(|s| s.reached_model.iter().any(|r| self.is_expected(r)))
    }

    pub fn cited_expected(&self) -> bool {
        self.cited.iter().any(|r| self.is_expected(r))
    }

    pub fn lost_at(&self) -> Where {
        if self.error.is_some() {
            Where::Error
        } else if self.cited_expected() {
            Where::Cited
        } else if self.reached_expected() {
            Where::InPromptNotCited
        } else if self.retrieved_expected() {
            Where::RetrievedNotInPrompt
        } else {
            Where::NeverRetrieved
        }
    }

    fn tool_searches(&self) -> impl Iterator<Item = (usize, &SearchTrace)> {
        self.searches
            .iter()
            .enumerate()
            .filter(|(_, s)| s.kind == "tool")
    }
}

fn spread(values: &[u32]) -> String {
    if values.is_empty() {
        return "n/a".into();
    }
    let mean = values.iter().map(|v| f64::from(*v)).sum::<f64>() / values.len() as f64;
    format!(
        "{mean:.0} ({} to {})",
        values.iter().min().unwrap_or(&0),
        values.iter().max().unwrap_or(&0)
    )
}

/// A short report over all traces of a run.
pub fn report(traces: &[&Trace]) -> String {
    let mut md = String::from("\n## Agent traces\n\n");
    let done: Vec<&Trace> = traces
        .iter()
        .copied()
        .filter(|t| t.error.is_none())
        .collect();
    let _ = writeln!(
        md,
        "{} answers traced, {} ended in an error (left out of the counts below). The full traces, \
         with every query and chunk id, are in the JSON trace file.\n",
        traces.len(),
        traces.len() - done.len()
    );

    let mut steps: BTreeMap<usize, usize> = BTreeMap::new();
    let mut stops: BTreeMap<String, usize> = BTreeMap::new();
    for t in &done {
        *steps.entry(t.steps).or_default() += 1;
        let stop = t.stop.map_or("none".to_owned(), |s| format!("{s:?}"));
        *stops.entry(stop).or_default() += 1;
    }
    md.push_str("| Model calls per answer | Answers |\n|---|---|\n");
    for (n, count) in &steps {
        let _ = writeln!(md, "| {n} | {count} |");
    }
    md.push_str("\n| Stop reason | Answers |\n|---|---|\n");
    for (stop, count) in &stops {
        let _ = writeln!(md, "| {stop} | {count} |");
    }

    let tool: Vec<(&Trace, usize, &SearchTrace)> = done
        .iter()
        .copied()
        .flat_map(|t| t.tool_searches().map(move |(i, s)| (t, i, s)))
        .collect();
    let with_expected = tool
        .iter()
        .filter(|(t, _, s)| s.retrieved.iter().any(|r| t.is_expected(r)))
        .count();
    let new_expected = tool
        .iter()
        .filter(|(t, i, s)| {
            s.retrieved.iter().any(|r| t.is_expected(r))
                && !t.searches[..*i]
                    .iter()
                    .any(|e| e.retrieved.iter().any(|r| t.is_expected(r)))
        })
        .count();
    let added = tool
        .iter()
        .filter(|(_, _, s)| !s.reached_model.is_empty())
        .count();
    let answers_with_search = done
        .iter()
        .filter(|t| t.tool_searches().next().is_some())
        .count();
    let _ = writeln!(
        md,
        "\nThe model searched again in {answers_with_search} of {} answers ({} extra searches). \
         Of those searches, {with_expected} returned an expected document, {new_expected} \
         returned one that the earlier searches had not, and {added} put a new chunk in the \
         prompt.",
        done.len(),
        tool.len()
    );

    let prompt: Vec<u32> = done.iter().map(|t| t.prompt_tokens).collect();
    let completion: Vec<u32> = done.iter().map(|t| t.completion_tokens).collect();
    let _ = writeln!(
        md,
        "\nTokens per answer, mean (lowest to highest): {} prompt, {} completion.",
        spread(&prompt),
        spread(&completion)
    );

    let mut failing: BTreeMap<&str, BTreeMap<Where, usize>> = BTreeMap::new();
    for t in traces {
        let at = t.lost_at();
        if at != Where::Cited {
            *failing
                .entry(t.id.as_str())
                .or_default()
                .entry(at)
                .or_default() += 1;
        }
    }
    if failing.is_empty() {
        md.push_str("\nEvery answer cited an expected document.\n");
        return md;
    }
    md.push_str(
        "\n### Answers that did not cite an expected document\n\nWhere the expected document was \
         lost, counted over the runs of each question.\n\n| Question | Expected | Where it was lost |\n|---|---|---|\n",
    );
    for (id, places) in &failing {
        let expected = traces
            .iter()
            .find(|t| t.id == *id)
            .map(|t| t.expected_sources.join(", "))
            .unwrap_or_default();
        let places: Vec<String> = places
            .iter()
            .map(|(w, n)| format!("{n} run(s): {}", w.label()))
            .collect();
        let _ = writeln!(md, "| {id} | {expected} | {} |", places.join("; "));
    }
    md
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(source: &str) -> Ref {
        Ref {
            chunk_id: format!("c-{source}"),
            source: source.into(),
            section: None,
        }
    }

    fn search(kind: &'static str, retrieved: &[&str], reached: &[&str]) -> SearchTrace {
        SearchTrace {
            query: "q".into(),
            kind,
            retrieved: retrieved.iter().map(|s| r(s)).collect(),
            reached_model: reached.iter().map(|s| r(s)).collect(),
        }
    }

    fn trace(id: &str, searches: Vec<SearchTrace>, cited: &[&str]) -> Trace {
        Trace {
            id: id.into(),
            expected_sources: vec!["want.md".into()],
            stop: Some(StopReason::Answered),
            steps: 1 + searches.len().saturating_sub(1),
            prompt_tokens: 100,
            completion_tokens: 20,
            searches,
            cited: cited.iter().map(|s| r(s)).collect(),
            ..Trace::default()
        }
    }

    #[test]
    fn a_failure_is_traced_to_the_step_that_lost_the_document() {
        let cited = trace(
            "a",
            vec![search("initial", &["want.md"], &["want.md"])],
            &["want.md"],
        );
        let ignored = trace(
            "b",
            vec![search("initial", &["want.md"], &["want.md"])],
            &["other.md"],
        );
        let budget = trace(
            "c",
            vec![search("initial", &["want.md"], &["other.md"])],
            &["other.md"],
        );
        let missing = trace(
            "d",
            vec![search("initial", &["other.md"], &["other.md"])],
            &["other.md"],
        );
        let mut failed = trace("e", vec![], &[]);
        failed.error = Some("boom".into());
        assert_eq!(
            [&cited, &ignored, &budget, &missing, &failed].map(|t| t.lost_at()),
            [
                Where::Cited,
                Where::InPromptNotCited,
                Where::RetrievedNotInPrompt,
                Where::NeverRetrieved,
                Where::Error
            ]
        );
    }

    #[test]
    fn the_report_counts_second_searches_and_names_failing_questions() {
        let found_late = trace(
            "x",
            vec![
                search("initial", &["other.md"], &["other.md"]),
                search("tool", &["want.md"], &["want.md"]),
            ],
            &["want.md"],
        );
        let lost = trace(
            "y",
            vec![search("initial", &["other.md"], &["other.md"])],
            &["other.md"],
        );
        let md = report(&[&found_late, &lost]);
        assert!(
            md.contains("searched again in 1 of 2 answers (1 extra searches)"),
            "{md}"
        );
        assert!(
            md.contains("returned one that the earlier searches had not"),
            "{md}"
        );
        assert!(
            md.contains("| y | want.md | 1 run(s): never retrieved |"),
            "{md}"
        );
        assert!(!md.contains("| x |"), "{md}");
    }
}
