# Reranker routing and candidate set size

How often `hybrid+auto` reranks, and what changes when the cross-encoder scores the top 5, 10 or
20 fused chunks (20 is the default).

## Setup

- Measured on 2026-12-08, one Windows laptop, 8 logical cores, CPU only, release build, Qdrant in
  Docker. `BGESmallENV15` embeddings, `JINARerankerV1TurboEn` reranker, 1,735 chunks.
- Two question sets: 57 ordinary answerable questions (of 60; the other 3 probe permissions) and
  20 questions that need two documents.
- Reproduce with `rag-rs eval --golden <set> --rerank-top <n>`.
- Ranks were identical on every repeat. Latency is the average over repeats of each run's mean and
  p95, with the lowest and highest in brackets: 3 repeats for size 5, 2 for sizes 10 and 20 (the
  third repeat was stopped because the machine was struggling). Leaks were 0 in every run.

## How often `hybrid+auto` reranks

| Set | Reranked |
|---|---|
| ordinary | 16 of 57 (28%); 18 of 60 counting the permission probes |
| two-document | 8 of 20 (40%) |

The routing rule looks only at the two first-stage results, so the candidate size does not change
which questions are reranked.

## 57 ordinary questions

| Mode | Candidates | Hit@1 | Hit@5 | MRR@10 | Mean ms | p95 ms |
|---|---|---|---|---|---|---|
| hybrid | none | 0.895 | 0.965 | 0.922 | 58 (57-61) | 67 (64-75) |
| hybrid+rerank | 5 | 0.930 | 0.965 | 0.942 | 271 (247-284) | 380 (302-442) |
| hybrid+rerank | 10 | 0.860 | 0.947 | 0.906 | 594 (531-657) | 807 (747-866) |
| hybrid+rerank | 20 | 0.842 | 0.965 | 0.898 | 1106 (1074-1138) | 1540 (1430-1651) |
| hybrid+auto | 5 | 0.930 | 0.965 | 0.942 | 149 (127-187) | 343 (308-409) |
| hybrid+auto | 10 | 0.895 | 0.947 | 0.924 | 247 (212-281) | 748 (628-867) |
| hybrid+auto | 20 | 0.912 | 0.965 | 0.933 | 403 (374-432) | 1283 (1217-1349) |

## 20 two-document questions

"All@5" is the share of questions with both documents in the top 5.

| Mode | Candidates | Hit@1 | MRR@10 | All@5 | Mean ms | p95 ms |
|---|---|---|---|---|---|---|
| hybrid | none | 0.950 | 0.975 | 0.60 | 63 (61-65) | 70 (65-75) |
| hybrid+rerank | 5 | 0.950 | 0.975 | 0.60 | 315 (287-338) | 401 (348-492) |
| hybrid+rerank | 10 | 0.950 | 0.975 | 0.60 | 583 (534-632) | 709 (625-793) |
| hybrid+rerank | 20 | 0.950 | 0.975 | 0.80 | 1289 (1259-1320) | 1548 (1528-1568) |
| hybrid+auto | 5 | 1.000 | 1.000 | 0.60 | 165 (159-173) | 348 (333-370) |
| hybrid+auto | 10 | 1.000 | 1.000 | 0.60 | 282 (248-317) | 694 (598-791) |
| hybrid+auto | 20 | 1.000 | 1.000 | 0.75 | 483 (480-486) | 1207 (1190-1224) |

## Churn against plain hybrid

Ordinary questions whose expected document changed rank (`-` is not retrieved):

| Mode | Candidates | Moved up | Moved down |
|---|---|---|---|
| hybrid+rerank | 5 | 3: rb14 (3 to 1), rb21 (2 to 1), rb48 (2 to 1) | 1: rb02 (1 to 2) |
| hybrid+rerank | 10 | 3: rb14, rb21, rb48 | 6: rb02 (1 to 2), rb12 (5 to 7), rb35 (1 to 2), rb37 (1 to 2), rb44 (1 to 2), rb46 (1 to 2) |
| hybrid+rerank | 20 | 3: rb14, rb21, rb48 | 6: rb02, rb26, rb35, rb43, rb44, rb46 (all 1 to 2) |
| hybrid+auto | 5 | 3: rb14, rb21, rb48 | 1: rb02 (1 to 2) |
| hybrid+auto | 10 | 3: rb14, rb21, rb48 | 4: rb02 (1 to 2), rb12 (5 to 7), rb37 (1 to 2), rb46 (1 to 2) |
| hybrid+auto | 20 | 3: rb14, rb21, rb48 | 2: rb02, rb46 (1 to 2) |

Two-document questions, by the rank of the first needed document and by whether both reach the
top 5:

| Mode | Candidates | First document up / down | Both in top 5: gained / lost |
|---|---|---|---|
| hybrid+rerank | 5 or 10 | mh07 / mh19 | none / none |
| hybrid+rerank | 20 | mh07 / mh19 | mh03, mh12, mh14, mh20 / none |
| hybrid+auto | 5 or 10 | mh07 / none | none / none |
| hybrid+auto | 20 | mh07 / none | mh03, mh12, mh14 / none |

## Reading

- On ordinary questions, 5 candidates scored best and cost about a quarter of the latency of 20.
- On two-document questions only 20 candidates found more of the second documents. A small set
  saves time but cannot pull a document up from below the cut.
- So neither size is better on both, and the default stays at 20.

## Limits

Small sets and no held-out set: these settings are compared on the same questions they would be
chosen on. A difference of one question is 1.8 points on the ordinary set and 5 points on the
two-document set. The questions were written by an AI assistant over one English corpus. Latency
comes from a laptop that was doing other work, so compare sizes roughly, not to the millisecond.
