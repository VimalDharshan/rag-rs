# Retrieval evaluation

Hit@k is the share of answerable questions whose expected document
appears among the top k distinct documents. MRR is the mean reciprocal rank
of the first expected document (0 beyond rank 10). Leaks counts forbidden
documents returned to a user who must not see them; it must be 0.

| Mode | Hit@1 | Hit@3 | Hit@5 | Hit@10 | MRR@10 | Leaks | Mean ms | p95 ms |
|---|---|---|---|---|---|---|---|---|
| vector | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 0 | 67 | 77 |
| bm25 | 0.850 | 1.000 | 1.000 | 1.000 | 0.908 | 0 | 7 | 9 |
| hybrid | 0.950 | 1.000 | 1.000 | 1.000 | 0.975 | 0 | 72 | 74 |
| hybrid+rerank | 0.950 | 1.000 | 1.000 | 1.000 | 0.975 | 0 | 1261 | 1422 |
| hybrid+graph | 0.750 | 0.950 | 1.000 | 1.000 | 0.860 | 0 | 288 | 591 |

## Multi-hop questions

Each question lists several documents it needs. All@k is the share of questions with every required document in the top k distinct documents; Coverage@k is the mean share of required documents found in the top k.

| Mode | Questions | All@5 | All@10 | Coverage@5 | Coverage@10 |
|---|---|---|---|---|---|
| vector | 20 | 0.650 | 0.650 | 0.825 | 0.825 |
| bm25 | 20 | 0.450 | 0.450 | 0.725 | 0.725 |
| hybrid | 20 | 0.600 | 0.600 | 0.800 | 0.800 |
| hybrid+rerank | 20 | 0.800 | 0.800 | 0.900 | 0.900 |
| hybrid+graph | 20 | 0.550 | 0.650 | 0.775 | 0.825 |

## MRR@10 by question category

| Category | Questions | vector | bm25 | hybrid | hybrid+rerank | hybrid+graph |
|---|---|---|---|---|---|---|
| multihop | 20 | 1.000 | 0.908 | 0.975 | 0.975 | 0.860 |

## Setup

- Date (UTC): 2026-12-06 06:10
- Machine: windows x86_64, 8 logical cores, AMD64 Family 23 Model 96 Stepping 1, AuthenticAMD
- Corpus: 120 documents, 1735 chunks, chunking `tokens:256:32`
- Questions: 20 (20 answerable)
- Embedding model: fastembed:BGESmallENV15
- Reranker: fastembed-rerank:JINARerankerV1TurboEn
- Retrieval: 50 candidates per retriever, RRF k = 60, reranker scores the top 20
- rag-rs version: 0.1.0
- Latency is measured per query after one warm-up query, on a single machine, with Qdrant in Docker.
