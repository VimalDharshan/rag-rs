use serde::{Deserialize, Serialize};

/// Cut-offs reported for hit rate.
pub const HIT_KS: [usize; 4] = [1, 3, 5, 10];
/// MRR is computed over the top 10 documents.
pub const MRR_CUTOFF: usize = 10;

/// What one question produced in one mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuestionOutcome {
    pub id: String,
    pub category: Option<String>,
    /// Whether the question has expected sources (negative questions do not).
    pub answerable: bool,
    /// 1-based rank of the first expected source among the distinct sources returned.
    pub first_relevant_rank: Option<usize>,
    /// For multi-hop questions: the 1-based rank of each required document, `None` if absent.
    /// Empty for ordinary questions.
    pub required_ranks: Vec<Option<usize>>,
    /// Number of forbidden sources found in the results. Must be zero.
    pub leaked: usize,
    pub latency_ms: f64,
}

/// Collapses ranked chunks to ranked distinct sources, keeping first appearance. Retrieval
/// returns chunks, but the golden set names documents, so a document ranks where its best chunk
/// ranks.
pub fn distinct_sources<'a>(sources: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut seen = std::collections::HashSet::new();
    sources.into_iter().filter(|s| seen.insert(*s)).collect()
}

/// Rank (1-based) of the first source in `ranked` that is in `expected`.
pub fn first_relevant_rank(ranked: &[&str], expected: &[String]) -> Option<usize> {
    ranked
        .iter()
        .position(|s| expected.iter().any(|e| e == s))
        .map(|p| p + 1)
}

/// Rank of each required source among the distinct sources returned.
pub fn required_ranks(ranked: &[&str], required: &[String]) -> Vec<Option<usize>> {
    required
        .iter()
        .map(|r| ranked.iter().position(|s| s == r).map(|p| p + 1))
        .collect()
}

pub fn count_leaks(ranked: &[&str], forbidden: &[String]) -> usize {
    ranked
        .iter()
        .filter(|s| forbidden.iter().any(|f| f == *s))
        .count()
}

/// Aggregate over the answerable questions of one mode.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModeMetrics {
    pub mode: String,
    pub questions: usize,
    pub answerable: usize,
    /// Fraction of answerable questions whose expected source is in the top k, for each of
    /// [`HIT_KS`].
    pub hit_at: Vec<(usize, f64)>,
    pub mrr_at_10: f64,
    /// Present when some questions list `required_sources`.
    pub multihop: Option<MultiHopMetrics>,
    pub leaks: usize,
    pub mean_latency_ms: f64,
    pub p95_latency_ms: f64,
}

/// Scores for questions that need several documents.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MultiHopMetrics {
    pub questions: usize,
    /// Share of questions where every required document is in the top 5 / top 10.
    pub all_at_5: f64,
    pub all_at_10: f64,
    /// Mean share of required documents found in the top 5 / top 10.
    pub coverage_at_5: f64,
    pub coverage_at_10: f64,
}

fn multihop(outcomes: &[QuestionOutcome]) -> Option<MultiHopMetrics> {
    let qs: Vec<&QuestionOutcome> = outcomes
        .iter()
        .filter(|o| !o.required_ranks.is_empty())
        .collect();
    if qs.is_empty() {
        return None;
    }
    let n = qs.len() as f64;
    let all = |k: usize| {
        qs.iter()
            .filter(|o| o.required_ranks.iter().all(|r| r.is_some_and(|r| r <= k)))
            .count() as f64
            / n
    };
    let cov = |k: usize| {
        qs.iter()
            .map(|o| {
                let found = o
                    .required_ranks
                    .iter()
                    .filter(|r| r.is_some_and(|r| r <= k))
                    .count();
                found as f64 / o.required_ranks.len() as f64
            })
            .fold(0.0, |a, x| a + x)
            / n
    };
    Some(MultiHopMetrics {
        questions: qs.len(),
        all_at_5: all(5),
        all_at_10: all(10),
        coverage_at_5: cov(5),
        coverage_at_10: cov(10),
    })
}

pub fn aggregate(mode: &str, outcomes: &[QuestionOutcome]) -> ModeMetrics {
    let answerable: Vec<&QuestionOutcome> = outcomes.iter().filter(|o| o.answerable).collect();
    let n = answerable.len().max(1) as f64;
    let hit_at = HIT_KS
        .iter()
        .map(|&k| {
            let hits = answerable
                .iter()
                .filter(|o| o.first_relevant_rank.is_some_and(|r| r <= k))
                .count();
            (k, hits as f64 / n)
        })
        .collect();
    let mrr = answerable
        .iter()
        .filter_map(|o| o.first_relevant_rank.filter(|r| *r <= MRR_CUTOFF))
        .map(|r| 1.0 / r as f64)
        // `fold`, not `sum`: summing an empty float iterator yields -0.0.
        .fold(0.0, |acc, x| acc + x)
        / n;
    let mut lat: Vec<f64> = outcomes.iter().map(|o| o.latency_ms).collect();
    lat.sort_by(f64::total_cmp);
    let mean = lat.iter().sum::<f64>() / lat.len().max(1) as f64;
    let p95 = lat
        .get(((lat.len() as f64 * 0.95).ceil() as usize).saturating_sub(1))
        .copied()
        .unwrap_or(0.0);
    ModeMetrics {
        mode: mode.to_owned(),
        questions: outcomes.len(),
        answerable: answerable.len(),
        hit_at,
        mrr_at_10: mrr,
        multihop: multihop(outcomes),
        leaks: outcomes.iter().map(|o| o.leaked).sum(),
        mean_latency_ms: mean,
        p95_latency_ms: p95,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| x.to_string()).collect()
    }

    fn outcome(rank: Option<usize>, answerable: bool, leaked: usize, ms: f64) -> QuestionOutcome {
        QuestionOutcome {
            id: "q".into(),
            category: None,
            answerable,
            first_relevant_rank: rank,
            required_ranks: vec![],
            leaked,
            latency_ms: ms,
        }
    }

    #[test]
    fn chunks_collapse_to_documents_by_first_appearance() {
        assert_eq!(distinct_sources(["a", "b", "a", "c", "b"]), ["a", "b", "c"]);
    }

    #[test]
    fn multihop_all_and_coverage() {
        let mk = |ranks: Vec<Option<usize>>| QuestionOutcome {
            required_ranks: ranks,
            ..outcome(Some(1), true, 0, 1.0)
        };
        let m = aggregate(
            "x",
            &[
                mk(vec![Some(1), Some(4)]),     // all within 5
                mk(vec![Some(2), Some(8)]),     // all within 10 only
                mk(vec![Some(3), None]),        // one missing
                outcome(Some(1), true, 0, 1.0), // ordinary question is ignored
            ],
        )
        .multihop
        .unwrap();
        assert_eq!(m.questions, 3);
        assert!((m.all_at_5 - 1.0 / 3.0).abs() < 1e-9);
        assert!((m.all_at_10 - 2.0 / 3.0).abs() < 1e-9);
        assert!((m.coverage_at_5 - (1.0 + 0.5 + 0.5) / 3.0).abs() < 1e-9);
        assert!((m.coverage_at_10 - (1.0 + 1.0 + 0.5) / 3.0).abs() < 1e-9);
        assert!(
            aggregate("y", &[outcome(Some(1), true, 0, 1.0)])
                .multihop
                .is_none()
        );
    }

    #[test]
    fn rank_and_leak_detection() {
        let ranked = ["x", "a", "y", "b"];
        assert_eq!(first_relevant_rank(&ranked, &s(&["b", "a"])), Some(2));
        assert_eq!(first_relevant_rank(&ranked, &s(&["z"])), None);
        assert_eq!(count_leaks(&ranked, &s(&["y", "b", "q"])), 2);
    }

    #[test]
    fn aggregate_computes_hit_rates_mrr_and_ignores_unanswerable_for_quality() {
        let outcomes = vec![
            outcome(Some(1), true, 0, 10.0),
            outcome(Some(2), true, 0, 20.0),
            outcome(Some(4), true, 0, 30.0),
            outcome(None, true, 0, 40.0),
            outcome(None, false, 1, 50.0),
        ];
        let m = aggregate("hybrid", &outcomes);
        assert_eq!((m.questions, m.answerable, m.leaks), (5, 4, 1));
        let hit = |k| m.hit_at.iter().find(|(kk, _)| *kk == k).unwrap().1;
        assert_eq!(hit(1), 0.25);
        assert_eq!(hit(3), 0.5);
        assert_eq!(hit(5), 0.75);
        let expected_mrr = (1.0 + 0.5 + 0.25) / 4.0;
        assert!((m.mrr_at_10 - expected_mrr).abs() < 1e-12);
        assert_eq!(m.mean_latency_ms, 30.0);
        assert_eq!(m.p95_latency_ms, 50.0);
    }

    #[test]
    fn mrr_ignores_ranks_beyond_the_cutoff_and_empty_input_is_safe() {
        let m = aggregate("m", &[outcome(Some(11), true, 0, 1.0)]);
        assert_eq!(m.mrr_at_10, 0.0);
        let empty = aggregate("m", &[]);
        assert_eq!(empty.mrr_at_10, 0.0);
    }
}
