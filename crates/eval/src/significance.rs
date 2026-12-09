//! Paired comparisons of two modes over the questions they were both scored on: how large is the
//! difference, and could it be luck of the draw of questions?
//!
//! Retrieval here has no sampling step, so there is no run-to-run noise to measure. The
//! uncertainty is in which questions were asked. Two tools are used, because they can disagree on
//! small sets:
//!
//! - a paired bootstrap: draw the questions again with replacement many times and look at the
//!   spread of the difference in means (95% percentile interval);
//! - an exact two-sided sign test on the questions where the two modes differ.

use crate::metrics::{MRR_CUTOFF, QuestionOutcome};
use std::collections::HashMap;

/// How many times the questions are drawn again.
pub const RESAMPLES: usize = 10_000;
/// Fixed, so the same input always gives the same interval.
const SEED: u64 = 17;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    /// The first expected document is ranked first (answerable questions).
    Hit1,
    /// Reciprocal rank of the first expected document, 0 beyond rank 10 (answerable questions).
    Mrr,
    /// Every required document is in the top 5 (multi-hop questions).
    All5,
}

impl Metric {
    pub fn name(self) -> &'static str {
        match self {
            Metric::Hit1 => "Hit@1",
            Metric::Mrr => "MRR@10",
            Metric::All5 => "All@5",
        }
    }

    /// The question's score, or `None` if the metric does not apply to it.
    fn value(self, o: &QuestionOutcome) -> Option<f64> {
        match self {
            Metric::Hit1 => o
                .answerable
                .then(|| f64::from(o.first_relevant_rank == Some(1))),
            Metric::Mrr => o.answerable.then(|| {
                o.first_relevant_rank
                    .filter(|r| *r <= MRR_CUTOFF)
                    .map_or(0.0, |r| 1.0 / r as f64)
            }),
            Metric::All5 => (!o.required_ranks.is_empty())
                .then(|| f64::from(o.required_ranks.iter().all(|r| r.is_some_and(|r| r <= 5)))),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    pub metric: Metric,
    /// Questions scored in both modes.
    pub n: usize,
    pub mean_a: f64,
    pub mean_b: f64,
    /// `mean_b - mean_a`.
    pub diff: f64,
    pub low: f64,
    pub high: f64,
    pub b_better: usize,
    pub a_better: usize,
    pub ties: usize,
    /// Exact two-sided sign test over the questions where the modes differ.
    pub sign_p: f64,
}

/// How a claim fares: the two tests agree it is not luck, agree that it may be, or disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Survives,
    Disputed,
    DoesNotSurvive,
}

impl Comparison {
    pub fn interval_excludes_zero(&self) -> bool {
        self.low > 0.0 || self.high < 0.0
    }

    pub fn verdict(&self) -> Verdict {
        match (self.interval_excludes_zero(), self.sign_p < 0.05) {
            (true, true) => Verdict::Survives,
            (false, false) => Verdict::DoesNotSurvive,
            _ => Verdict::Disputed,
        }
    }
}

/// Compares mode `b` against mode `a` on `metric`, over the questions present in both.
pub fn compare(a: &[QuestionOutcome], b: &[QuestionOutcome], metric: Metric) -> Option<Comparison> {
    let in_b: HashMap<&str, &QuestionOutcome> = b.iter().map(|o| (o.id.as_str(), o)).collect();
    let pairs: Vec<(f64, f64)> = a
        .iter()
        .filter_map(|x| {
            let y = in_b.get(x.id.as_str())?;
            Some((metric.value(x)?, metric.value(y)?))
        })
        .collect();
    if pairs.is_empty() {
        return None;
    }
    let n = pairs.len();
    let diffs: Vec<f64> = pairs.iter().map(|(x, y)| y - x).collect();
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let (mean_a, mean_b) = (
        mean(&pairs.iter().map(|p| p.0).collect::<Vec<_>>()),
        mean(&pairs.iter().map(|p| p.1).collect::<Vec<_>>()),
    );

    let mut state = SEED;
    let mut draws: Vec<f64> = (0..RESAMPLES)
        .map(|_| {
            let total: f64 = (0..n)
                .map(|_| diffs[((u128::from(next(&mut state)) * n as u128) >> 64) as usize])
                .sum();
            total / n as f64
        })
        .collect();
    draws.sort_by(f64::total_cmp);
    let low = draws[(RESAMPLES as f64 * 0.025) as usize];
    let high = draws[(RESAMPLES as f64 * 0.975).ceil() as usize - 1];

    let b_better = diffs.iter().filter(|d| **d > 1e-12).count();
    let a_better = diffs.iter().filter(|d| **d < -1e-12).count();
    Some(Comparison {
        metric,
        n,
        mean_a,
        mean_b,
        diff: mean_b - mean_a,
        low,
        high,
        b_better,
        a_better,
        ties: n - b_better - a_better,
        sign_p: sign_test(b_better, a_better),
    })
}

/// splitmix64.
fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Two-sided exact binomial test of `wins` against `losses` under "either is equally likely".
pub fn sign_test(wins: usize, losses: usize) -> f64 {
    let n = wins + losses;
    if n == 0 {
        return 1.0;
    }
    let k = wins.min(losses);
    // C(n, i) / 2^n, built up iteratively to stay in range.
    let mut term = 0.5_f64.powi(n as i32);
    let mut tail = term;
    for i in 1..=k {
        term *= (n - i + 1) as f64 / i as f64;
        tail += term;
    }
    (2.0 * tail).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(id: usize, rank: Option<usize>) -> QuestionOutcome {
        QuestionOutcome {
            id: format!("q{id}"),
            category: None,
            answerable: true,
            first_relevant_rank: rank,
            required_ranks: vec![],
            leaked: 0,
            latency_ms: 0.0,
        }
    }

    #[test]
    fn four_wins_and_no_losses_is_p_0_125() {
        assert!((sign_test(4, 0) - 0.125).abs() < 1e-12);
        assert!((sign_test(0, 4) - 0.125).abs() < 1e-12);
        assert_eq!(sign_test(3, 3), 1.0);
        assert_eq!(sign_test(0, 0), 1.0);
        // 9 of 10: two-sided p = 2 * 11 / 1024.
        assert!((sign_test(9, 1) - 22.0 / 1024.0).abs() < 1e-12);
    }

    #[test]
    fn identical_modes_have_a_zero_interval_and_a_clear_gain_does_not() {
        let a: Vec<_> = (0..30).map(|i| outcome(i, Some(2))).collect();
        let same = compare(&a, &a, Metric::Hit1).unwrap();
        assert_eq!((same.low, same.high, same.ties), (0.0, 0.0, 30));
        assert_eq!(same.verdict(), Verdict::DoesNotSurvive);

        let b: Vec<_> = (0..30).map(|i| outcome(i, Some(1))).collect();
        let better = compare(&a, &b, Metric::Hit1).unwrap();
        assert_eq!((better.diff, better.b_better), (1.0, 30));
        assert_eq!(better.verdict(), Verdict::Survives);
    }

    #[test]
    fn the_interval_is_repeatable_and_brackets_the_difference() {
        let a: Vec<_> = (0..57).map(|i| outcome(i, Some(1 + i % 2))).collect();
        let b: Vec<_> = (0..57)
            .map(|i| outcome(i, Some(1 + (i + (i < 8) as usize) % 2)))
            .collect();
        let first = compare(&a, &b, Metric::Mrr).unwrap();
        assert_eq!(first, compare(&a, &b, Metric::Mrr).unwrap());
        assert!(
            first.low <= first.diff && first.diff <= first.high,
            "{first:?}"
        );
    }

    #[test]
    fn a_rare_win_can_split_the_two_tests() {
        // Four questions gain and none lose, out of twenty: the bootstrap interval stays above
        // zero, the exact test cannot reach 0.05.
        let mut a: Vec<_> = (0..20).map(|i| outcome(i, Some(1))).collect();
        let b: Vec<_> = (0..20).map(|i| outcome(i, Some(1))).collect();
        for q in &mut a[..4] {
            q.first_relevant_rank = Some(2);
        }
        let c = compare(&a, &b, Metric::Hit1).unwrap();
        assert!(c.interval_excludes_zero(), "{c:?}");
        assert!(c.sign_p > 0.05);
        assert_eq!(c.verdict(), Verdict::Disputed);
    }
}
