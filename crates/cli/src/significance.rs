//! `rag-rs significance`: which of the retrieval claims survive a paired test, computed from the
//! per-question results already stored in `eval/`. Nothing is retrieved again.

use anyhow::{Context, Result};
use rag_eval::QuestionOutcome;
use rag_eval::significance::{Comparison, Metric, RESAMPLES, Verdict, compare};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

#[derive(Deserialize)]
struct Stored {
    outcomes: BTreeMap<String, Vec<QuestionOutcome>>,
}

struct Claim {
    text: &'static str,
    a: (&'static str, &'static str),
    b: (&'static str, &'static str),
    metric: Metric,
}

const GOLDEN: &str = "eval/report.json";
const MULTIHOP: &str = "eval/multihop_report.json";
const G5: &str = "eval/rerank_runs/golden-top5.json";
const G20: &str = "eval/rerank_runs/golden-top20.json";
const M5: &str = "eval/rerank_runs/multihop-top5.json";
const M20: &str = "eval/rerank_runs/multihop-top20.json";

fn claims() -> Vec<Claim> {
    use Metric::{All5, Hit1, Mrr};
    let c = |text, a, b, metric| Claim { text, a, b, metric };
    vec![
        c(
            "Hybrid beats vector (ordinary questions)",
            (GOLDEN, "vector"),
            (GOLDEN, "hybrid"),
            Hit1,
        ),
        c(
            "Hybrid beats vector (ordinary questions)",
            (GOLDEN, "vector"),
            (GOLDEN, "hybrid"),
            Mrr,
        ),
        c(
            "Reranking (top 20) finds more two-document answers than hybrid",
            (MULTIHOP, "hybrid"),
            (MULTIHOP, "hybrid+rerank"),
            All5,
        ),
        c(
            "Reranking (top 20) is worse than hybrid (ordinary questions)",
            (G20, "hybrid"),
            (G20, "hybrid+rerank"),
            Hit1,
        ),
        c(
            "Reranking (top 20) is worse than hybrid (ordinary questions)",
            (G20, "hybrid"),
            (G20, "hybrid+rerank"),
            Mrr,
        ),
        c(
            "Reranking the top 5 beats hybrid (ordinary questions)",
            (G5, "hybrid"),
            (G5, "hybrid+rerank"),
            Hit1,
        ),
        c(
            "Reranking the top 5 beats hybrid (ordinary questions)",
            (G5, "hybrid"),
            (G5, "hybrid+rerank"),
            Mrr,
        ),
        c(
            "Top 5 beats top 20 for the reranker (ordinary questions)",
            (G20, "hybrid+rerank"),
            (G5, "hybrid+rerank"),
            Hit1,
        ),
        c(
            "Top 5 beats top 20 for the reranker (ordinary questions)",
            (G20, "hybrid+rerank"),
            (G5, "hybrid+rerank"),
            Mrr,
        ),
        c(
            "Top 5 loses to top 20 for the reranker (two-document questions)",
            (M20, "hybrid+rerank"),
            (M5, "hybrid+rerank"),
            All5,
        ),
        c(
            "hybrid+auto beats hybrid (ordinary questions, top 20)",
            (G20, "hybrid"),
            (G20, "hybrid+auto"),
            Hit1,
        ),
        c(
            "hybrid+auto beats hybrid (ordinary questions, top 20)",
            (G20, "hybrid"),
            (G20, "hybrid+auto"),
            Mrr,
        ),
        c(
            "hybrid+auto beats hybrid (two-document questions, top 20)",
            (M20, "hybrid"),
            (M20, "hybrid+auto"),
            All5,
        ),
    ]
}

fn load(path: &str, cache: &mut BTreeMap<String, Stored>) -> Result<()> {
    if !cache.contains_key(path) {
        let bytes = std::fs::read(path).with_context(|| format!("reading {path}"))?;
        let stored: Stored =
            serde_json::from_slice(&bytes).with_context(|| format!("parsing {path}"))?;
        cache.insert(path.to_owned(), stored);
    }
    Ok(())
}

fn verdict_text(c: &Comparison) -> &'static str {
    match c.verdict() {
        Verdict::Survives => "survives",
        Verdict::Disputed => "disputed: the tests disagree",
        Verdict::DoesNotSurvive => "does not survive",
    }
}

pub fn run(out: &Path) -> Result<()> {
    let mut files = BTreeMap::new();
    let mut rows = Vec::new();
    for claim in claims() {
        for (path, _) in [claim.a, claim.b] {
            load(path, &mut files)?;
        }
        let side = |(path, mode): (&str, &str)| -> Result<&Vec<QuestionOutcome>> {
            files[path]
                .outcomes
                .get(mode)
                .with_context(|| format!("{path} has no mode {mode}"))
        };
        let result = compare(side(claim.a)?, side(claim.b)?, claim.metric)
            .with_context(|| format!("no questions to compare for: {}", claim.text))?;
        rows.push((claim, result));
    }

    let mut md = String::from("# Which claims survive a significance test\n\n");
    let _ = writeln!(
        md,
        "Computed from the per-question results stored in `eval/` (`rag-rs significance`); no \
         retrieval was run again. Each row compares mode B with mode A on the questions both \
         were scored on. The difference is B minus A.\n"
    );
    md.push_str(
        "| Claim | Metric | A | B | Questions | A | B | Difference | 95% interval | B better / A better / same | Sign test p | Verdict |\n|---|---|---|---|---|---|---|---|---|---|---|---|\n",
    );
    for (claim, c) in &rows {
        let _ = writeln!(
            md,
            "| {} | {} | {} | {} | {} | {:.3} | {:.3} | {:+.3} | {:+.3} to {:+.3} | {} / {} / {} | {:.3} | {} |",
            claim.text,
            c.metric.name(),
            claim.a.1,
            claim.b.1,
            c.n,
            c.mean_a,
            c.mean_b,
            c.diff,
            c.low,
            c.high,
            c.b_better,
            c.a_better,
            c.ties,
            c.sign_p,
            verdict_text(c),
        );
    }
    let count = |v: Verdict| rows.iter().filter(|(_, c)| c.verdict() == v).count();
    let _ = writeln!(
        md,
        "\nOf {} comparisons ({} claims, some measured two ways): {} survive, {} are disputed and {} do not survive.",
        rows.len(),
        rows.iter()
            .map(|(claim, _)| claim.text)
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        count(Verdict::Survives),
        count(Verdict::Disputed),
        count(Verdict::DoesNotSurvive)
    );
    let _ = write!(
        md,
        "
## How to read it

- **Interval:** the questions were drawn again with replacement {RESAMPLES} times; 95% of the
  resulting differences in means fall inside it (percentile bootstrap, fixed seed). Retrieval has
  no sampling step, so this measures which questions happened to be asked, not run-to-run noise.
- **Sign test:** an exact two-sided test on only the questions where the two modes differ. It
  ignores how big each difference is.
- **Verdict:** a claim survives when the interval excludes zero and the sign test is below 0.05.
  It does not survive when neither is true. The two disagree when a few questions change in one
  direction: the bootstrap then tends to look more certain than the exact test.
- Counts are over the same questions in each pair: 57 answerable ordinary questions, and the 20
  two-document questions. The two sets are separate, so a claim about one says nothing about the
  other.

## What this does not fix

- Every comparison above was looked at and none is corrected for that, so borderline results
  could be chance on that account alone.
- The questions were written by an AI assistant over one corpus, and the same questions were
  used to choose settings (see below), so every interval here is optimistic about new data.
- Top 5 and top 20 were compared on the same questions they would be chosen on.

## Tuned on the test set

After the first run the BM25 misses were inspected: question words such as \"what\" matched
section titles and outranked real answers, so an English stop-word filter was added. BM25 MRR@10
went from 0.801 to 0.818 and hybrid MRR@10 from 0.881 to 0.922 on the same questions. There is
no held-out set, so that improvement is a fit to this set and not a measurement of how it would
do on new questions. A held-out set of questions written by people who have not seen the system
is the thing that would settle it.
"
    );
    std::fs::write(out, &md).with_context(|| format!("writing {}", out.display()))?;
    println!("{md}");
    Ok(())
}
