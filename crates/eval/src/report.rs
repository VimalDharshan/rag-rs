use crate::metrics::{HIT_KS, ModeMetrics, QuestionOutcome, aggregate};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt::Write;

/// Everything needed to interpret (and try to reproduce) the numbers.
#[derive(Debug, Clone, Serialize)]
pub struct Environment {
    pub date_utc: String,
    pub os: String,
    pub arch: String,
    pub cpu: String,
    pub logical_cores: usize,
    pub embed_model: String,
    pub rerank_model: Option<String>,
    pub chunking: String,
    pub candidates: usize,
    pub rerank_top: usize,
    pub rrf_k: f32,
    pub documents: usize,
    pub chunks: u64,
    pub questions: usize,
    pub rag_rs_version: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub environment: Environment,
    pub modes: Vec<ModeMetrics>,
    /// Outcomes per mode, for the per-category breakdown and for debugging individual misses.
    pub outcomes: BTreeMap<String, Vec<QuestionOutcome>>,
    /// The revoke-then-ask check, when it was run.
    pub revoke: Option<crate::revoke::RevokeCheck>,
}

impl Report {
    pub fn new(environment: Environment, runs: Vec<(String, Vec<QuestionOutcome>)>) -> Self {
        let modes = runs.iter().map(|(m, o)| aggregate(m, o)).collect();
        Self {
            environment,
            modes,
            outcomes: runs.into_iter().collect(),
            revoke: None,
        }
    }

    pub fn with_revoke(mut self, check: crate::revoke::RevokeCheck) -> Self {
        self.revoke = Some(check);
        self
    }

    /// Why this run must not pass a quality gate; empty means it passes. A leak in any mode
    /// fails. `min_hit5` and `min_mrr` apply to hybrid, the default search mode.
    pub fn gate_failures(&self, min_hit5: Option<f64>, min_mrr: Option<f64>) -> Vec<String> {
        let mut failures: Vec<String> = self
            .modes
            .iter()
            .filter(|m| m.leaks > 0)
            .map(|m| format!("{}: {} leaks", m.mode, m.leaks))
            .collect();
        if let Some(check) = &self.revoke {
            failures.extend(check.failures());
        }
        if min_hit5.is_none() && min_mrr.is_none() {
            return failures;
        }
        let Some(hybrid) = self.modes.iter().find(|m| m.mode == "hybrid") else {
            failures.push("hybrid was not run".into());
            return failures;
        };
        let hit5 = hybrid.hit_at.iter().find(|(k, _)| *k == 5).map(|(_, v)| *v);
        for (name, value, min) in [
            ("Hit@5", hit5, min_hit5),
            ("MRR@10", Some(hybrid.mrr_at_10), min_mrr),
        ] {
            if let Some(min) = min
                && value.is_none_or(|v| v < min)
            {
                let got = value.map_or("missing".into(), |v| format!("{v:.3}"));
                failures.push(format!("hybrid {name} is {got}, below {min:.3}"));
            }
        }
        failures
    }

    /// Which questions moved between two modes. Two modes can have the same score while
    /// different questions succeed.
    fn write_churn(&self, s: &mut String) {
        let pairs: Vec<(&str, &str)> = [
            ("vector", "hybrid"),
            ("hybrid", "hybrid+rerank"),
            ("hybrid", "hybrid+auto"),
            ("hybrid", "hybrid+graph"),
        ]
        .into_iter()
        .filter(|(a, b)| self.outcomes.contains_key(*a) && self.outcomes.contains_key(*b))
        .collect();
        if pairs.is_empty() {
            return;
        }
        let _ = writeln!(s, "\n## Churn between modes\n");
        let _ = writeln!(
            s,
            "Answerable questions whose first expected document changed rank (up means closer \
             to rank 1; `-` means not retrieved). Retrieval has no sampling step, so each mode \
             is run once.\n"
        );
        let _ = writeln!(s, "| From | To | Moved up | Moved down |");
        let _ = writeln!(s, "|---|---|---|---|");
        let rank = |r: Option<usize>| r.map_or("-".to_owned(), |r| r.to_string());
        for (from, to) in pairs {
            let (mut up, mut down) = (Vec::new(), Vec::new());
            for a in self.outcomes[from].iter().filter(|o| o.answerable) {
                let Some(b) = self.outcomes[to].iter().find(|o| o.id == a.id) else {
                    continue;
                };
                let (was, is) = (a.first_relevant_rank, b.first_relevant_rank);
                if was == is {
                    continue;
                }
                let entry = format!("{} ({} to {})", a.id, rank(was), rank(is));
                if is.unwrap_or(usize::MAX) < was.unwrap_or(usize::MAX) {
                    up.push(entry);
                } else {
                    down.push(entry);
                }
            }
            let cell = |v: Vec<String>| {
                if v.is_empty() {
                    "none".to_owned()
                } else {
                    format!("{}: {}", v.len(), v.join(", "))
                }
            };
            let _ = writeln!(s, "| {from} | {to} | {} | {} |", cell(up), cell(down));
        }
    }

    pub fn to_markdown(&self) -> String {
        let e = &self.environment;
        let mut s = String::new();
        let _ = writeln!(s, "# Retrieval evaluation\n");
        let _ = writeln!(
            s,
            "Hit@k is the share of answerable questions whose expected document"
        );
        let _ = writeln!(
            s,
            "appears among the top k distinct documents. MRR is the mean reciprocal rank"
        );
        let _ = writeln!(
            s,
            "of the first expected document (0 beyond rank 10). Leaks counts forbidden"
        );
        let _ = writeln!(
            s,
            "documents returned to a user who must not see them; it must be 0.\n"
        );

        let _ = write!(s, "| Mode |");
        for k in HIT_KS {
            let _ = write!(s, " Hit@{k} |");
        }
        let _ = writeln!(s, " MRR@10 | Leaks | Mean ms | p95 ms |");
        let _ = writeln!(s, "|---|{}---|---|---|---|", "---|".repeat(HIT_KS.len()));
        for m in &self.modes {
            let _ = write!(s, "| {} |", m.mode);
            for (_, v) in &m.hit_at {
                let _ = write!(s, " {v:.3} |");
            }
            let _ = writeln!(
                s,
                " {:.3} | {} | {:.0} | {:.0} |",
                m.mrr_at_10, m.leaks, m.mean_latency_ms, m.p95_latency_ms
            );
        }

        if self.modes.iter().any(|m| m.multihop.is_some()) {
            let _ = writeln!(s, "\n## Multi-hop questions\n");
            let _ = writeln!(
                s,
                "Each question lists several documents it needs. All@k is the share of questions \
                 with every required document in the top k distinct documents; Coverage@k is the \
                 mean share of required documents found in the top k.\n"
            );
            let _ = writeln!(
                s,
                "| Mode | Questions | All@5 | All@10 | Coverage@5 | Coverage@10 |"
            );
            let _ = writeln!(s, "|---|---|---|---|---|---|");
            for m in &self.modes {
                if let Some(h) = &m.multihop {
                    let _ = writeln!(
                        s,
                        "| {} | {} | {:.3} | {:.3} | {:.3} | {:.3} |",
                        m.mode,
                        h.questions,
                        h.all_at_5,
                        h.all_at_10,
                        h.coverage_at_5,
                        h.coverage_at_10
                    );
                }
            }
        }

        self.write_churn(&mut s);
        if let Some(check) = &self.revoke {
            s.push_str(&check.to_markdown());
        }

        let categories: Vec<String> = self
            .outcomes
            .values()
            .flatten()
            .filter_map(|o| o.category.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        if !categories.is_empty() {
            let _ = writeln!(s, "\n## MRR@10 by question category\n");
            let _ = write!(s, "| Category | Questions |");
            for m in &self.modes {
                let _ = write!(s, " {} |", m.mode);
            }
            let _ = writeln!(s);
            let _ = writeln!(s, "|---|---|{}", "---|".repeat(self.modes.len()));
            for c in categories {
                let mut row = String::new();
                let mut n = 0;
                for m in &self.modes {
                    let subset: Vec<QuestionOutcome> = self.outcomes[&m.mode]
                        .iter()
                        .filter(|o| o.category.as_deref() == Some(c.as_str()))
                        .cloned()
                        .collect();
                    let agg = aggregate(&m.mode, &subset);
                    n = agg.answerable;
                    let _ = write!(row, " {:.3} |", agg.mrr_at_10);
                }
                let _ = writeln!(s, "| {c} | {n} |{row}");
            }
        }

        let _ = writeln!(s, "\n## Setup\n");
        let _ = writeln!(s, "- Date (UTC): {}", e.date_utc);
        let _ = writeln!(
            s,
            "- Machine: {} {}, {} logical cores, {}",
            e.os, e.arch, e.logical_cores, e.cpu
        );
        let _ = writeln!(
            s,
            "- Corpus: {} documents, {} chunks, chunking `{}`",
            e.documents, e.chunks, e.chunking
        );
        let _ = writeln!(
            s,
            "- Questions: {} ({} answerable)",
            e.questions,
            self.modes.first().map_or(0, |m| m.answerable)
        );
        let _ = writeln!(s, "- Embedding model: {}", e.embed_model);
        let _ = writeln!(
            s,
            "- Reranker: {}",
            e.rerank_model.as_deref().unwrap_or("none")
        );
        let _ = writeln!(
            s,
            "- Retrieval: {} candidates per retriever, RRF k = {}, reranker scores the top {}",
            e.candidates, e.rrf_k, e.rerank_top
        );
        let _ = writeln!(s, "- rag-rs version: {}", e.rag_rs_version);
        let _ = writeln!(
            s,
            "- Latency is measured per query after one warm-up query, on a single machine, with Qdrant in Docker."
        );
        s
    }
}

/// `YYYY-MM-DD HH:MM` for a Unix timestamp, without a date-time dependency.
pub fn format_utc(unix_secs: u64) -> String {
    // Minute precision, for a report header.
    rag_core::time::rfc3339(unix_secs)[..16].replace('T', " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> Environment {
        Environment {
            date_utc: "2026-01-01 00:00".into(),
            os: "windows".into(),
            arch: "x86_64".into(),
            cpu: "test cpu".into(),
            logical_cores: 8,
            embed_model: "m".into(),
            rerank_model: None,
            chunking: "tokens:256:32".into(),
            candidates: 50,
            rerank_top: 20,
            rrf_k: 60.0,
            documents: 2,
            chunks: 5,
            questions: 2,
            rag_rs_version: "0.1.0".into(),
        }
    }

    fn outcome(cat: &str, rank: Option<usize>) -> QuestionOutcome {
        QuestionOutcome {
            id: "q".into(),
            category: Some(cat.into()),
            answerable: true,
            first_relevant_rank: rank,
            required_ranks: vec![],
            leaked: 0,
            latency_ms: 5.0,
        }
    }

    #[test]
    fn markdown_contains_table_categories_and_setup() {
        let runs = vec![
            (
                "vector".to_string(),
                vec![outcome("lexical", Some(1)), outcome("paraphrase", None)],
            ),
            (
                "bm25".to_string(),
                vec![outcome("lexical", Some(2)), outcome("paraphrase", Some(1))],
            ),
        ];
        let md = Report::new(env(), runs).to_markdown();
        assert!(
            md.contains("| vector | 0.500 | 0.500 | 0.500 | 0.500 | 0.500 | 0 | 5 | 5 |"),
            "{md}"
        );
        assert!(md.contains("| paraphrase | 1 | 0.000 | 1.000 |"), "{md}");
        assert!(md.contains("Corpus: 2 documents, 5 chunks"));
        assert!(md.contains("Reranker: none"));
    }

    #[test]
    fn churn_lists_both_directions_when_the_scores_are_equal() {
        let named = |id: &str, rank| QuestionOutcome {
            id: id.into(),
            ..outcome("lexical", rank)
        };
        let runs = vec![
            (
                "hybrid".to_string(),
                vec![named("a", Some(1)), named("b", None)],
            ),
            (
                "hybrid+rerank".to_string(),
                vec![named("a", None), named("b", Some(1))],
            ),
        ];
        let md = Report::new(env(), runs).to_markdown();
        assert!(
            md.contains("| hybrid | hybrid+rerank | 1: b (- to 1) | 1: a (1 to -) |"),
            "{md}"
        );
    }

    #[test]
    fn utc_formatting_matches_known_timestamps() {
        assert_eq!(format_utc(0), "1970-01-01 00:00");
        assert_eq!(format_utc(1_000_000_000), "2001-09-09 01:46");
        assert_eq!(format_utc(1_782_864_000), "2026-07-01 00:00");
    }
}

#[cfg(test)]
mod gate_tests {
    use super::*;

    fn report(hit5: f64, mrr: f64, leaks: usize) -> Report {
        let environment = Environment {
            date_utc: String::new(),
            os: String::new(),
            arch: String::new(),
            cpu: String::new(),
            logical_cores: 1,
            embed_model: String::new(),
            rerank_model: None,
            chunking: String::new(),
            candidates: 1,
            rerank_top: 1,
            rrf_k: 60.0,
            documents: 1,
            chunks: 1,
            questions: 1,
            rag_rs_version: String::new(),
        };
        let mut report = Report::new(environment, Vec::new());
        report.modes.push(crate::ModeMetrics {
            mode: "hybrid".into(),
            questions: 1,
            answerable: 1,
            hit_at: vec![(5, hit5)],
            mrr_at_10: mrr,
            multihop: None,
            leaks,
            mean_latency_ms: 0.0,
            p95_latency_ms: 0.0,
        });
        report
    }

    #[test]
    fn leaks_and_low_scores_fail() {
        assert!(
            report(0.96, 0.92, 0)
                .gate_failures(Some(0.93), Some(0.89))
                .is_empty()
        );
        assert_eq!(report(0.96, 0.92, 1).gate_failures(None, None).len(), 1);
        assert_eq!(
            report(0.90, 0.80, 0)
                .gate_failures(Some(0.93), Some(0.89))
                .len(),
            2
        );
    }
}
