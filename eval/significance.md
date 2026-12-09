# Which claims survive a significance test

Computed from the per-question results stored in `eval/` (`rag-rs significance`); no retrieval was run again. Each row compares mode B with mode A on the questions both were scored on. The difference is B minus A.

| Claim | Metric | A | B | Questions | A | B | Difference | 95% interval | B better / A better / same | Sign test p | Verdict |
|---|---|---|---|---|---|---|---|---|---|---|---|
| Hybrid beats vector (ordinary questions) | Hit@1 | vector | hybrid | 57 | 0.860 | 0.895 | +0.035 | -0.053 to +0.140 | 5 / 3 / 49 | 0.727 | does not survive |
| Hybrid beats vector (ordinary questions) | MRR@10 | vector | hybrid | 57 | 0.922 | 0.922 | +0.000 | -0.063 to +0.060 | 6 / 5 / 46 | 1.000 | does not survive |
| Reranking (top 20) finds more two-document answers than hybrid | All@5 | hybrid | hybrid+rerank | 20 | 0.600 | 0.800 | +0.200 | +0.050 to +0.400 | 4 / 0 / 16 | 0.125 | disputed: the tests disagree |
| Reranking (top 20) is worse than hybrid (ordinary questions) | Hit@1 | hybrid | hybrid+rerank | 57 | 0.895 | 0.842 | -0.053 | -0.158 to +0.053 | 3 / 6 / 48 | 0.508 | does not survive |
| Reranking (top 20) is worse than hybrid (ordinary questions) | MRR@10 | hybrid | hybrid+rerank | 57 | 0.922 | 0.898 | -0.023 | -0.079 to +0.029 | 3 / 6 / 48 | 0.508 | does not survive |
| Reranking the top 5 beats hybrid (ordinary questions) | Hit@1 | hybrid | hybrid+rerank | 57 | 0.895 | 0.930 | +0.035 | -0.035 to +0.105 | 3 / 1 / 53 | 0.625 | does not survive |
| Reranking the top 5 beats hybrid (ordinary questions) | MRR@10 | hybrid | hybrid+rerank | 57 | 0.922 | 0.942 | +0.020 | -0.018 to +0.061 | 3 / 1 / 53 | 0.625 | does not survive |
| Top 5 beats top 20 for the reranker (ordinary questions) | Hit@1 | hybrid+rerank | hybrid+rerank | 57 | 0.842 | 0.930 | +0.088 | +0.018 to +0.158 | 5 / 0 / 52 | 0.062 | disputed: the tests disagree |
| Top 5 beats top 20 for the reranker (ordinary questions) | MRR@10 | hybrid+rerank | hybrid+rerank | 57 | 0.898 | 0.942 | +0.044 | +0.009 to +0.079 | 5 / 0 / 52 | 0.062 | disputed: the tests disagree |
| Top 5 loses to top 20 for the reranker (two-document questions) | All@5 | hybrid+rerank | hybrid+rerank | 20 | 0.800 | 0.600 | -0.200 | -0.400 to -0.050 | 0 / 4 / 16 | 0.125 | disputed: the tests disagree |
| hybrid+auto beats hybrid (ordinary questions, top 20) | Hit@1 | hybrid | hybrid+auto | 57 | 0.895 | 0.912 | +0.018 | -0.053 to +0.088 | 3 / 2 / 52 | 1.000 | does not survive |
| hybrid+auto beats hybrid (ordinary questions, top 20) | MRR@10 | hybrid | hybrid+auto | 57 | 0.922 | 0.933 | +0.012 | -0.026 to +0.056 | 3 / 2 / 52 | 1.000 | does not survive |
| hybrid+auto beats hybrid (two-document questions, top 20) | All@5 | hybrid | hybrid+auto | 20 | 0.600 | 0.750 | +0.150 | +0.000 to +0.300 | 3 / 0 / 17 | 0.250 | does not survive |

Of 13 comparisons (8 claims, some measured two ways): 0 survive, 4 are disputed and 9 do not survive.

## How to read it

- **Interval:** the questions were drawn again with replacement 10000 times; 95% of the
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

After the first run the BM25 misses were inspected: question words such as "what" matched
section titles and outranked real answers, so an English stop-word filter was added. BM25 MRR@10
went from 0.801 to 0.818 and hybrid MRR@10 from 0.881 to 0.922 on the same questions. There is
no held-out set, so that improvement is a fit to this set and not a measurement of how it would
do on new questions. A held-out set of questions written by people who have not seen the system
is the thing that would settle it.
