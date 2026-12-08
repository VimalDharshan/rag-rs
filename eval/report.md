# Retrieval evaluation

Hit@k is the share of answerable questions whose expected document
appears among the top k distinct documents. MRR is the mean reciprocal rank
of the first expected document (0 beyond rank 10). Leaks counts forbidden
documents returned to a user who must not see them; it must be 0.

| Mode | Hit@1 | Hit@3 | Hit@5 | Hit@10 | MRR@10 | Leaks | Mean ms | p95 ms |
|---|---|---|---|---|---|---|---|---|
| vector | 0.860 | 0.982 | 1.000 | 1.000 | 0.922 | 0 | 73 | 85 |
| bm25 | 0.772 | 0.860 | 0.860 | 0.895 | 0.818 | 0 | 8 | 10 |
| hybrid | 0.895 | 0.947 | 0.965 | 0.965 | 0.922 | 0 | 81 | 89 |
| hybrid+rerank | 0.842 | 0.947 | 0.965 | 0.965 | 0.898 | 0 | 1068 | 1253 |
| hybrid+graph | 0.789 | 0.930 | 0.965 | 0.965 | 0.859 | 0 | 321 | 643 |

## Churn between modes

Answerable questions whose first expected document changed rank (up means closer to rank 1; `-` means not retrieved). Retrieval has no sampling step, so each mode is run once.

| From | To | Moved up | Moved down |
|---|---|---|---|
| vector | hybrid | 6: rb02 (2 to 1), rb18 (2 to 1), rb21 (3 to 2), rb31 (2 to 1), rb40 (2 to 1), rb46 (2 to 1) | 5: rb12 (2 to 5), rb14 (1 to 3), rb16 (5 to -), rb48 (1 to 2), rb49 (1 to -) |
| hybrid | hybrid+rerank | 3: rb14 (3 to 1), rb21 (2 to 1), rb48 (2 to 1) | 6: rb02 (1 to 2), rb26 (1 to 2), rb35 (1 to 2), rb43 (1 to 2), rb44 (1 to 2), rb46 (1 to 2) |
| hybrid | hybrid+graph | 2: rb16 (- to 4), rb48 (2 to 1) | 9: rb07 (1 to 3), rb12 (5 to -), rb21 (2 to 3), rb23 (1 to 5), rb40 (1 to 2), rb42 (1 to 2), rb43 (1 to 2), rb45 (1 to 2), rb46 (1 to 2) |

## MRR@10 by question category

| Category | Questions | vector | bm25 | hybrid | hybrid+rerank | hybrid+graph |
|---|---|---|---|---|---|---|
| access | 4 | 1.000 | 0.750 | 1.000 | 1.000 | 1.000 |
| lexical | 29 | 0.983 | 0.983 | 1.000 | 0.966 | 0.955 |
| paraphrase | 24 | 0.835 | 0.631 | 0.814 | 0.800 | 0.719 |

## Setup

- Date (UTC): 2026-12-07 12:54
- Machine: windows x86_64, 8 logical cores, AMD64 Family 23 Model 96 Stepping 1, AuthenticAMD
- Corpus: 120 documents, 1735 chunks, chunking `tokens:256:32`
- Questions: 60 (57 answerable)
- Embedding model: fastembed:BGESmallENV15
- Reranker: fastembed-rerank:JINARerankerV1TurboEn
- Retrieval: 50 candidates per retriever, RRF k = 60, reranker scores the top 20
- rag-rs version: 0.1.0
- Latency is measured per query after one warm-up query, on a single machine, with Qdrant in Docker.
