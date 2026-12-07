# Chunking comparison: structure-aware vs. plain token windows

Both strategies use 256-token chunks with 32 tokens of overlap, counted with the embedding
model's tokenizer.

- `structure` (default): splits Markdown along headings, paragraphs and code blocks (chunks are
  at most 256 tokens, overlap up to 32) and stores the heading path in the section field.
- `window`: fixed windows of exactly 256 tokens (the last one in a document may be shorter),
  each starting 224 tokens after the previous one, ignoring headings, paragraphs and sentences.
  No heading path is stored. A window can start or end inside a word.

The document title is stored for both, so BM25 can match it in either.

## Results

| Mode | Strategy | Hit@1 | Hit@3 | Hit@5 | MRR@10 | Leaks |
|---|---|---|---|---|---|---|
| vector | structure | 0.860 | 0.982 | 1.000 | 0.922 | 0 |
| vector | window | 0.842 | 0.982 | 0.982 | 0.909 | 0 |
| bm25 | structure | 0.772 | 0.860 | 0.860 | 0.818 | 0 |
| bm25 | window | 0.807 | 0.930 | 0.982 | 0.878 | 0 |
| hybrid | structure | 0.895 | 0.947 | 0.965 | 0.922 | 0 |
| hybrid | window | 0.877 | 0.965 | 0.982 | 0.919 | 0 |
| hybrid+rerank | structure | 0.842 | 0.947 | 0.965 | 0.898 | 0 |
| hybrid+rerank | window | 0.860 | 0.965 | 0.982 | 0.917 | 0 |

Chunk counts: structure 1735, window 1492 (120 documents each).

## MRR@10 by question category (structure / window)

| Category | Questions | vector | bm25 | hybrid | hybrid+rerank |
|---|---|---|---|---|---|
| access | 4 | 1.000 / 1.000 | 0.750 / 0.812 | 1.000 / 1.000 | 1.000 / 1.000 |
| lexical | 29 | 0.983 / 0.948 | 0.983 / 0.983 | 1.000 / 1.000 | 0.966 / 0.983 |
| paraphrase | 24 | 0.835 / 0.847 | 0.631 / 0.762 | 0.814 / 0.807 | 0.800 / 0.823 |

## Per question: where the first correct document ranked higher

| Mode | Better with structure | Better with window | Same |
|---|---|---|---|
| vector | 6 | 4 | 47 |
| bm25 | 3 | 10 | 44 |
| hybrid | 3 | 4 | 50 |
| hybrid+rerank | 3 | 5 | 49 |

## Reading

Structure-aware chunking did not show a clear advantage on this evaluation.

- BM25 is where the two differ visibly, and it favours **windows** (MRR@10 0.878 against 0.818),
  mostly on paraphrase questions (0.762 against 0.631).
- Hybrid is effectively the same (0.922 structure, 0.919 window). Structure is ahead on Hit@1
  and behind on Hit@3 and Hit@5.
- Vector search is slightly better with structure (0.922 against 0.909); reranked search is
  slightly better with windows (0.917 against 0.898). Both gaps are small.
- Neither strategy leaked a forbidden document.

The cause of the BM25 difference was not investigated. One untested possibility is that the
window index has fewer chunks (1492 against 1735), so each holds more text on average.

## Limits

- 60 questions (57 answerable) on one corpus (the Rust Book plus a few permission-test
  documents). One question is about 1.8 points of Hit@k, so gaps of one or two questions mean
  nothing. No significance test was run.
- Scoring is by document: it does not check that the returned chunk holds the answer or reads
  well as context. Section labels and cleaner boundaries may matter for citations and answers,
  and this evaluation does not measure that.
- One chunk size and overlap. Other sizes could change the ranking.

## Setup

- Date (UTC): 2026-12-07 13:02 (structure), 2026-12-07 13:07 (window)
- Machine: windows x86_64, 8 logical cores, AMD64 Family 23 Model 96 Stepping 1, AuthenticAMD
- Corpus: 120 documents; chunking `tokens:256:32` and `window-tokens:256:32`
- Questions: `eval/golden_questions.jsonl`, 60 (57 answerable)
- Embedding model: fastembed:BGESmallENV15
- Reranker: fastembed-rerank:JINARerankerV1TurboEn
- Retrieval: 50 candidates per retriever, RRF k = 60, reranker scores the top 20
- rag-rs version: 0.1.0 plus the `chunk_strategy` setting
- Each strategy had its own Qdrant collection and data directory.

To reproduce (PowerShell, with Qdrant running), once per strategy:

```powershell
$env:RAGRS_CHUNK_STRATEGY = "window"; $env:RAGRS_DATA_DIR = "data/cmp-window"; $env:RAGRS_QDRANT_COLLECTION = "cmp_chunk_window"
cargo run --release -p rag-rs -- ingest ./eval/corpus
cargo run --release -p rag-rs -- eval --out data/cmp-window/report.md
```
