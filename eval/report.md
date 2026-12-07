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
