# rag-rs

A document question-answering system in Rust, built in phases: hybrid retrieval (vector plus
keyword), permissions-aware search, cited streaming answers, tracing and an evaluation harness.

Status: early. Ingestion, indexing, search (vector, BM25, hybrid, reranked) with in-query
permissions, and an evaluation harness work. Answer generation, streaming, the HTTP API,
authentication and observability do not exist yet.

## What works today

`rag-rs ingest <path>` indexes a folder of Markdown and text files:

- Loads `.md`, `.markdown` and `.txt` (UTF-8). Other extensions are counted and skipped.
- Reads an optional front matter block (Markdown and text) with `title:` and `acl:` (comma-separated groups). This
  is a small `key: value` subset, not full YAML.
- Splits into overlapping chunks along Markdown structure and records the heading path as the
  chunk's section. Size and overlap are counted in tokens of the embedding model's own tokenizer
  by default (256 tokens, 32 overlap) or in characters (`RAGRS_CHUNK_UNIT=chars`). The
  defaults are a starting point, not tuned values; the eval phase is meant to pick them.
- Embeds locally with fastembed (default model `BGESmallENV15`, 384 dimensions).
- Writes vectors and payload to Qdrant and text to a tantivy keyword index.
- Skips unchanged documents by content hash. A document is re-indexed when its bytes, ACL
  groups, chunk settings or embedding model change.
- `--prune` removes documents whose files disappeared, `--force` re-indexes everything,
  `--reset` wipes both indexes first.

`rag-rs status` shows document and chunk counts in the manifest, tantivy and Qdrant.

`rag-rs search "question" --group engineering --mode hybrid+rerank` searches as a user with the
given groups. Modes: `vector`, `bm25`, `hybrid` (reciprocal rank fusion of the two) and
`hybrid+rerank` (a local cross-encoder reorders the top 20). Permission groups are applied
inside the Qdrant filter and the tantivy query, never after retrieval. A caller with no groups
sees nothing.

`rag-rs eval` runs `eval/golden_questions.jsonl` through all four modes and writes
`eval/report.md` and `eval/report.json`.

## Quickstart

Requires Rust (stable, edition 2024) and Docker.

```powershell
docker compose -f docker/docker-compose.yml up -d
cargo run --release -p rag-rs -- ingest ./eval/corpus
cargo run --release -p rag-rs -- ingest ./eval/corpus   # second run: nothing to do
cargo run --release -p rag-rs -- search "how do I share state between threads" --mode hybrid
cargo run --release -p rag-rs -- eval
```

The first run downloads the embedding model (and, for search, the reranker) from Hugging Face
into `data/models`. Ingesting the 117-document sample corpus took about 4 minutes on the
machine listed in the report (debug build, CPU only).
Set `RAGRS_EMBED_MODEL=hash` and `RAGRS_CHUNK_UNIT=chars` to use an offline test embedder
instead (poor quality, for trying the pipeline only).

## Evaluation results

60 questions over 117 documents (1,732 chunks): the Rust Book chapters plus four small
documents used for permission tests. Full report with setup: `eval/report.md`.

| Mode | Hit@1 | Hit@3 | Hit@5 | Hit@10 | MRR@10 | Leaks | Mean ms |
|---|---|---|---|---|---|---|---|
| vector | 0.860 | 0.982 | 1.000 | 1.000 | 0.922 | 0 | 62 |
| bm25 | 0.772 | 0.860 | 0.860 | 0.895 | 0.818 | 0 | 4 |
| hybrid | 0.895 | 0.947 | 0.965 | 0.965 | 0.922 | 0 | 66 |
| hybrid+rerank | 0.842 | 0.947 | 0.965 | 0.965 | 0.898 | 0 | 988 |

Measured on one Windows machine (8 logical cores, CPU only), Qdrant in Docker, model
`BGESmallENV15`, reranker `JINARerankerV1TurboEn`, chunks of 256 tokens with 32 overlap.

How to read this honestly:

- **No mode clearly beats vector search on this set.** Hybrid has the highest Hit@1 (51 of 57
  questions against 49), but a lower Hit@10, and the same MRR. Reranking did not help here and
  costs about 15 times the latency. Differences of one or two questions are noise at this size.
- **BM25 alone is weakest on paraphrased questions** (MRR 0.631) and equal on questions that
  reuse the document's words (0.983), which is the expected pattern.
- **The questions were written by an AI assistant**, from the book's chapter list, not by
  independent annotators, and only the listed chapter counts as correct even when other
  chapters also answer the question. Categories are my own labels.
- **This is not an untouched test set.** After the first run I inspected BM25 misses, found
  that question words such as "what" matched section titles and outranked real answers, and
  added an English stop-word filter. BM25 MRR went from 0.801 to 0.818 and hybrid from 0.881 to
  0.922. Any further tuning against these questions would overfit them.
- **Leaks is 0**, but only 3 questions probe permissions, so this
  shows the mechanism works, not that it is exhaustively tested.
- The Rust Book is English technical prose with clear headings. Results on messy or
  non-English documents may differ, and have not been measured.

## Configuration

Defaults, then an optional `rag-rs.toml`, then `RAGRS_*` environment variables.

| Variable | Default |
|---|---|
| `RAGRS_QDRANT_URL` | `http://localhost:6334` (gRPC port) |
| `RAGRS_QDRANT_COLLECTION` | `rag_rs_chunks` |
| `RAGRS_DATA_DIR` | `./data` |
| `RAGRS_EMBED_MODEL` | `BGESmallENV15` |
| `RAGRS_RERANK_MODEL` | `JINARerankerV1TurboEn` (`none` disables reranking) |
| `RAGRS_CHUNK_UNIT` | `tokens` (or `chars`; `hash` embedder needs `chars`) |
| `RAGRS_CHUNK_SIZE` / `RAGRS_CHUNK_OVERLAP` | `256` / `32` (in the chosen unit) |
| `RAGRS_LOG_LEVEL` / `RAGRS_LOG_FORMAT` | `info` / `text` (or `json`) |

## Layout

```
crates/core        domain types, config, tracing setup
crates/embed       Embedder and Reranker traits, fastembed implementations, offline test embedder
crates/retrieval   Qdrant and tantivy schemas, writers and searchers, RRF fusion, retriever
crates/ingest      loaders, chunker, manifest, ingest pipeline
crates/eval        golden-question loader, metrics, report
crates/cli         the `rag-rs` binary
eval/              sample corpus, golden questions, latest report
docker/            docker-compose.yml for Qdrant and Postgres
docs/              design notes
```

## Design notes

- The ingest manifest (`data/manifest.json`) records what is indexed. Before skipping, ingest
  checks that Qdrant and tantivy still hold as many chunks as the manifest claims, and
  re-indexes everything if not.
- Chunk ids are derived from the document id and chunk position, so re-indexing overwrites
  instead of duplicating.
- Qdrant and tantivy are written one after the other, not atomically. A crash mid-run is safe
  because the manifest is written last and re-ingesting is idempotent.
- Postgres is started by compose but not used yet.

## Limitations

- No PDF or HTML loaders yet.
- Search results are not yet exposed over HTTP, and nothing generates answers yet.
- The BM25 index uses English stemming and stop words only.
- One corpus root per data directory: source ids are paths relative to the root.
- Only one ingest can run at a time per data directory (tantivy writer lock).
- Group membership is supplied by the caller; there is no authentication yet.

## Development

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Unit tests need no network, Qdrant or model download. The Qdrant integration test is `#[ignore]`d; run it with `cargo test --workspace -- --ignored` while compose is up (this also runs the real-tokenizer chunking test, which downloads the model if missing).

## License

MIT. See `LICENSE`.
