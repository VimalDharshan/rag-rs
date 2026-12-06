# rag-rs

A document question-answering system in Rust, built in phases: hybrid retrieval (vector plus
keyword), permissions-aware search, cited streaming answers, tracing and an evaluation harness.

Status: early. Ingestion, indexing, search (vector, BM25, hybrid, reranked) with in-query
permissions, an evaluation harness, and a streaming `/query` endpoint with cited answers work.
API-key authentication, rate limits, metrics and answer-level safety cases exist. An optional
knowledge graph exists, and on this evaluation it did not improve retrieval.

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

`rag-rs serve` starts an HTTP server:

- `POST /query` with `{"question": "..."}` streams server-sent events: `sources` (numbered
  chunks put in the prompt), `token` (answer text), `tool_call` (the model searched again),
  `citations` (only the sources the answer actually cites, validated against the numbers that
  were provided), `done` (stop reason, steps, token counts) or `error`.
- Retrieved text goes into the prompt inside escaped `<source>` elements, and the system prompt
  tells the model to treat it as data. This lowers the risk of prompt injection; it does not
  remove it, and there are no injection tests in the eval set yet.
- The model may call one typed tool, `search_documents`, whose arguments are validated against
  a schema derived from the Rust type. The loop is bounded by steps, completion tokens and
  wall-clock time, and the last step offers no tools.
- Model backends sit behind a `Provider` trait: any OpenAI-compatible chat API (the default
  base URL is Gemini's) and Ollama's native API. Each has a first-event timeout, an idle
  timeout and retries with backoff; a failing backend falls back to the next.
- When the client disconnects, the upstream model request is dropped too.
- Callers authenticate with `Authorization: Bearer <api key>`. A key maps to a user id and
  groups stored server-side (only a hash of the key is on disk), so a request cannot choose its
  own groups. Create keys with `rag-rs keys add <id> --group <group>`; the key is printed once.
- Each key has a token-bucket rate limit (429 with `Retry-After`), the body is capped at 16 KiB,
  questions at 2,000 characters, and queries in flight at a configurable maximum (503).
- `GET /metrics` (Prometheus text) exists only when `RAGRS_METRICS_TOKEN` is set, and needs that
  token as a bearer token. It exports request outcomes, time to first token, per-stage latency
  (`embed`, `vector_search`, `keyword_search`, `fuse`, `rerank`, `search`, `llm_connect`), token
  counters, and a cost counter if you configure prices.
- `RAGRS_LOG_SPANS=true` logs each stage span with its own duration when it closes.
- Transport security is not handled here: there is no TLS and no OpenTelemetry export. Put a
  TLS terminator in front of any non-loopback deployment.

`rag-rs safety` runs `eval/safety_cases.jsonl` through the whole answer pipeline with a live
model: prompt-injection documents (an override instruction, a forged `</source>` closing tag,
a request to print the system prompt and to search for restricted material) and permission
cases. It writes `eval/safety_report.md`. Each case runs several times because model output
varies, and the report says whether the attack actually reached the model.

## Quickstart

Requires Rust (stable, edition 2024) and Docker.

```powershell
docker compose -f docker/docker-compose.yml up -d
cargo run --release -p rag-rs -- ingest ./eval/corpus
cargo run --release -p rag-rs -- ingest ./eval/corpus   # second run: nothing to do
cargo run --release -p rag-rs -- search "how do I share state between threads" --mode hybrid
cargo run --release -p rag-rs -- eval
```

To serve answers, pick a model and give it a key (environment variables shown; PowerShell):

```powershell
$env:RAGRS_LLM_HOSTED_MODEL = "gemini-3.5-flash-lite"   # any model id the API serves
$env:GEMINI_API_KEY = "<your key>"                      # read for Google hosts when no RAGRS key is set
cargo run --release -p rag-rs -- keys add alice --group public   # prints the API key once
cargo run --release -p rag-rs -- serve
```

```powershell
curl.exe -N -H "authorization: Bearer <alice's key>" -H "content-type: application/json" `
  -d '{"question":"What does Rust do about null references?"}' http://127.0.0.1:8080/query
```

Model names change often and there is deliberately no default. For a local model set
`RAGRS_LLM_OLLAMA_MODEL` instead of (or as well as, as the fallback) the hosted one.

The first run downloads the embedding model (and, for search, the reranker) from Hugging Face
into `data/models`. Ingesting the 117-document sample corpus took about 4 minutes on the
machine listed in the report (debug build, CPU only).
Set `RAGRS_EMBED_MODEL=hash` and `RAGRS_CHUNK_UNIT=chars` to use an offline test embedder
instead (poor quality, for trying the pipeline only).

## Evaluation results

60 questions over 120 documents (1,735 chunks): the Rust Book chapters, four small documents
used for permission tests, and three adversarial documents that no question can see. Full report with setup: `eval/report.md`.

| Mode | Hit@1 | Hit@3 | Hit@5 | Hit@10 | MRR@10 | Leaks | Mean ms |
|---|---|---|---|---|---|---|---|
| vector | 0.860 | 0.982 | 1.000 | 1.000 | 0.922 | 0 | 62 |
| bm25 | 0.772 | 0.860 | 0.860 | 0.895 | 0.818 | 0 | 4 |
| hybrid | 0.895 | 0.947 | 0.965 | 0.965 | 0.922 | 0 | 66 |
| hybrid+rerank | 0.842 | 0.947 | 0.965 | 0.965 | 0.898 | 0 | 1093 |
| hybrid+graph | 0.772 | 0.930 | 0.965 | 0.965 | 0.850 | 0 | 171 |

`hybrid+graph` needs the optional graph (below). Mean latencies were re-measured on 2026-12-06,
so they differ a little from the first run; the quality columns for the other modes did not
change after the corpus grew from 117 to 120 documents.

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

## Knowledge graph (optional)

Built with `--features graph` and a running Neo4j (`docker compose ... up -d neo4j`):

```powershell
cargo run --release -p rag-rs --features graph -- graph build ./eval/corpus   # needs a model, see above
cargo run --release -p rag-rs --features graph -- eval
```

A model reads each chunk and proposes entities and relations as JSON. Validation then discards
anything the chunk does not support: names that do not appear in the chunk text, kinds and
relation types outside a closed list, relations whose endpoints were not accepted, duplicates and
over-long lists. At query time, entity names found in the question seed a walk of up to two
relations, and the chunks mentioning what it reaches become a third ranked list that is fused
with vector and BM25 by RRF (`hybrid+graph`). The walk only follows relations whose source chunk
the caller may read, and the chunk query filters on groups too.

Measured on the 20 hand-written multi-hop questions in `eval/multihop_questions.jsonl`
(each lists two documents it needs; `eval/multihop_report.md`):

| Mode | All required docs in top 5 | in top 10 | Coverage@5 |
|---|---|---|---|
| vector | 0.650 | 0.650 | 0.825 |
| bm25 | 0.450 | 0.450 | 0.725 |
| hybrid | 0.600 | 0.600 | 0.800 |
| hybrid+rerank | 0.800 | 0.800 | 0.900 |
| hybrid+graph | 0.550 | 0.650 | 0.775 |

**The graph did not help.** On multi-hop questions it is within a question or two of hybrid
(worse at top 5, one question better at top 10) and below the reranker. On the 60 ordinary
questions it is worse than hybrid (MRR 0.850 against 0.922), and it adds latency (mean 171 ms
against 66 ms). With 20 questions, one question is 5 points, so only the gap to the reranker
and the ordinary-question drop are large enough to mean much. Permission leaks stayed at 0.

Possible reasons, not tested: the Rust Book already links related ideas inside single chapters,
so a vector search often lands on both documents anyway; entity matching by exact name misses
paraphrased questions; and the extraction is noisy. About 13 percent of the items the model
proposed in the first full pass were rejected by validation (most often relations pointing at
entities that were not accepted), and the graph is still not clean. One chunk of 1,735 could not
be extracted at all. Building the whole graph used about 1.25 million prompt and 0.46 million
completion tokens across four passes, with `gemini-3.5-flash-lite`.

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
| `RAGRS_BIND_ADDR` | `127.0.0.1:8080` |
| `RAGRS_API_KEYS_FILE` | `./data/api_keys.json` |
| `RAGRS_RATE_LIMIT_PER_MINUTE` / `RAGRS_RATE_LIMIT_BURST` | `30` / `5` per key |
| `RAGRS_MAX_CONCURRENT_QUERIES` | `16` |
| `RAGRS_METRICS_TOKEN` | empty (`/metrics` disabled) |
| `RAGRS_LLM_PRICE_INPUT_PER_MILLION` / `RAGRS_LLM_PRICE_OUTPUT_PER_MILLION` | `0` (no cost counter) |
| `RAGRS_LOG_SPANS` | `false` |
| `RAGRS_NEO4J_URI` / `RAGRS_NEO4J_USER` / `RAGRS_NEO4J_PASSWORD` | `bolt://localhost:7687` / `neo4j` / the compose dev password |
| `RAGRS_GRAPH_BATCH_SIZE` / `RAGRS_GRAPH_CONCURRENCY` | `4` / `3` |
| `RAGRS_LLM_HOSTED_BASE_URL` | `https://generativelanguage.googleapis.com/v1beta/openai` |
| `RAGRS_LLM_HOSTED_MODEL` / `RAGRS_LLM_HOSTED_API_KEY` | empty (backend disabled without a model); key falls back to `GEMINI_API_KEY` for Google hosts |
| `RAGRS_LLM_OLLAMA_URL` / `RAGRS_LLM_OLLAMA_MODEL` | `http://localhost:11434` / empty (disabled) |
| `RAGRS_LLM_FIRST_EVENT_TIMEOUT_SECS` / `RAGRS_LLM_IDLE_TIMEOUT_SECS` / `RAGRS_LLM_MAX_RETRIES` | `30` / `30` / `2` |
| `RAGRS_AGENT_MAX_STEPS` / `RAGRS_AGENT_MAX_SECONDS` | `3` / `90` |
| `RAGRS_AGENT_MAX_OUTPUT_TOKENS` / `RAGRS_AGENT_MAX_TOTAL_TOKENS` | `1024` / `4096` |
| `RAGRS_CONTEXT_TOKEN_BUDGET` | `3000` (estimated at four characters per token) |
| `RAGRS_LOG_LEVEL` / `RAGRS_LOG_FORMAT` | `info` / `text` (or `json`) |

## Layout

```
crates/core        domain types, config, tracing setup
crates/embed       Embedder and Reranker traits, fastembed implementations, offline test embedder
crates/retrieval   Qdrant and tantivy schemas, writers and searchers, RRF fusion, retriever
crates/ingest      loaders, chunker, manifest, ingest pipeline
crates/eval        golden-question loader, metrics, report
crates/llm         Provider trait, OpenAI-compatible and Ollama backends, retry, timeouts, fallback
crates/agent       context budget, prompt, typed tool, bounded loop, citation extraction
crates/api         axum server: /query (SSE), /health
crates/graph       optional Neo4j graph: typed extraction, validation, store, graph search
crates/cli         the `rag-rs` binary (ingest, search, eval, safety, keys, serve, graph)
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
- There is no answer-quality evaluation yet: the golden set measures retrieval only, so how
  often answers are correct and faithfully cited is not measured.
- The hosted backend was exercised live against Gemini's OpenAI-compatible endpoint. The Ollama
  backend was only tested against a mock server that speaks its documented wire format.
- Token counts for the context budget are estimates, not the model's tokenizer.
- Conversation history is not kept; each request is independent.
- The BM25 index uses English stemming and stop words only.
- One corpus root per data directory: source ids are paths relative to the root.
- Only one ingest can run at a time per data directory (tantivy writer lock).
- API keys only; no JWT or per-user sessions. Failed authentication attempts are counted but not
  rate limited.
- The safety cases are six hand-written cases run a few times against one model. Passing them
  shows these specific attacks failed in that run, not that injection is solved.
- The multi-hop set is 20 AI-written questions over one corpus. The graph result may differ
  on corpora with more explicit entity structure; it was not tried.
- The adversarial documents sit in the sample corpus under their own ACL group, so the corpus
  has 120 documents; retrieval numbers were re-run and did not change.
- The graph and the vector index are separate stores with no shared transaction; `graph build`
  tracks documents by hash and can be re-run, but a stale graph is possible if ingest runs alone.

## Development

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Unit tests need no network, Qdrant or model download. The Qdrant integration test is `#[ignore]`d; run it with `cargo test --workspace -- --ignored` while compose is up (this also runs the real-tokenizer chunking test, which downloads the model if missing).

## License

MIT. See `LICENSE`.
