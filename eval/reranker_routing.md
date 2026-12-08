# Reranking only when it is likely to help

Reranking every query costs about a second on this machine and did not help ordinary questions,
but it did help two-document ones. `hybrid+auto` reranks only when vector search and BM25 disagree
on the top document.

Measured on 2026-12-08 (machine and models as in `report.md`). Leaks were 0 in every run.

| Set | Mode | Hit@1 | Hit@5 | MRR@10 | Both documents in top 5 | Mean ms |
|---|---|---|---|---|---|---|
| 57 ordinary | hybrid | 0.895 | 0.965 | 0.922 | | 57 |
| 57 ordinary | hybrid+rerank | 0.842 | 0.965 | 0.898 | | 952 |
| 57 ordinary | hybrid+auto | 0.912 | 0.965 | 0.933 | | 357 |
| 20 two-document | hybrid | 0.950 | 1.000 | 0.975 | 0.60 | 60 |
| 20 two-document | hybrid+rerank | 0.950 | 1.000 | 0.975 | 0.80 | 1084 |
| 20 two-document | hybrid+auto | 1.000 | 1.000 | 1.000 | 0.75 | 493 |

It reranked 16 of the 57 ordinary and 8 of the 20 two-document questions.

Latency percentiles and smaller candidate sets are measured in
[rerank_candidates.md](rerank_candidates.md).

## Reading

`hybrid+auto` was no worse than plain hybrid on either set and found both documents for three more
two-document questions, one short of always reranking, at a lower average latency. The slowest
queries are as slow as before.

It is an option (`--mode hybrid+auto`), not the default: on ordinary questions the gain is one
question, which could easily be chance.

## Other rules tried

Computed from the per-question results, not built:

| Rerank when | Ordinary MRR@10 (reranked) | Two-document: both in top 5 (reranked) |
|---|---|---|
| the question looks compound (a pattern on "and how", "difference", "both"...) | 0.922 (16/57) | 0.75 (17/20) |
| the question has 20 or more words | 0.922 (0/57) | 0.70 (11/20) |

The wording rule was dropped: it follows the phrasing of the two-document questions, which an AI
assistant wrote to a pattern.

## Limits

Small sets, no held-out set: the rule was chosen on the same questions it is scored on. A
different corpus or embedding model could change how often the two searches disagree.
