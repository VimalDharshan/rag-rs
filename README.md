# rag-rs

[![CI](https://github.com/VimalDharshan/rag-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/VimalDharshan/rag-rs/actions/workflows/ci.yml)
[![Retrieval eval](https://github.com/VimalDharshan/rag-rs/actions/workflows/eval.yml/badge.svg)](https://github.com/VimalDharshan/rag-rs/actions/workflows/eval.yml)

A document question-answering service in Rust that answers with citations, never shows a user
a chunk they are not allowed to read, and ships with the evaluation that tells you whether each
retrieval step is worth its cost. It does hybrid retrieval (vector plus BM25, fused with RRF,
optionally reranked), enforces permissions inside the index queries, streams cited answers over
SSE with cancellation, and reports honest numbers, including the ones where an idea did not help.

This project is written up in a series of LinkedIn posts, one per measurement. The whole
series is summed up in
[one article](https://www.linkedin.com/pulse/i-built-rag-system-rust-measured-everything-most-my-wins-n-hau8c/).
Issues are welcome; feature pull requests aren't accepted.

![rag-rs architecture](docs/architecture.svg)

Status: a reference implementation built in phases, not a product. Everything below was compiled
and run; where something was only tested against a mock, or did not improve results, the text
says so. See [Limitations](#limitations).

## Quickstart

Requires Rust 1.92 or later and Docker.

```powershell
docker compose -f docker/docker-compose.yml up -d
cargo run --release -p rag-rs -- ingest ./eval/corpus
cargo run --release -p rag-rs -- search "how do I share state between threads" --mode hybrid
cargo run --release -p rag-rs -- eval
```

Run it a second time and ingest does nothing: unchanged files are skipped by content hash. If only
a document's ACL groups change, ingest rewrites the groups in place (a Qdrant payload update and a
tantivy rewrite from the stored text) without chunking or embedding, and says so in its summary
line.

When a document's text changes it is chunked again, but only chunk texts without a cached vector
are embedded, and the summary says how many were computed and how many reused. With the default
chunker, adding one sentence to Rust Book chapters of 5 to 59 chunks re-embedded 1 to 3 chunks;
adding a paragraph of about 150 tokens re-embedded 1 to 4. With the fixed-window chunker
(`RAGRS_CHUNK_STRATEGY=window`) the cache helps far less: an edit near the top moves every later
boundary, so every chunk was embedded again. Numbers and method are in
[ADR 0002](docs/adr/0002-ingest-manifest.md#embedding-cache).

The first run downloads the embedding model (and, for reranked search, the reranker) from Hugging
Face into `data/models`. Ingesting the sample corpus took under 3 minutes on the machine listed
in `eval/report.md` (release build, CPU only, model download included).

To serve answers, pick a model and give it a key (PowerShell):

```powershell
$env:RAGRS_LLM_HOSTED_MODEL = "gemini-3.5-flash-lite"   # any model id the API serves
$env:GEMINI_API_KEY = "<your key>"                      # read for Google hosts when no RAGRS key is set
cargo run --release -p rag-rs -- keys add alice --group public   # prints the API key once
cargo run --release -p rag-rs -- serve
```

```powershell
Set-Content q.json '{"question":"What does Rust do about null references?"}' -Encoding ascii
curl.exe -N -H "authorization: Bearer <alice's key>" -H "content-type: application/json" --data-binary "@q.json" http://127.0.0.1:8080/query
```

Model names change often, so there is deliberately no default. For a local model set
`RAGRS_LLM_OLLAMA_MODEL` instead of, or as the fallback to, the hosted one. A real captured
response is in [docs/demo.md](docs/demo.md). Every command and endpoint is described in
[docs/usage.md](docs/usage.md).

Set `RAGRS_EMBED_MODEL=hash` and `RAGRS_CHUNK_UNIT=chars` for an offline test embedder (poor
quality, for trying the pipeline only).

### Run everything in containers

```powershell
$env:GEMINI_API_KEY = "<your key>"; $env:RAGRS_LLM_HOSTED_MODEL = "gemini-3.5-flash-lite"
docker compose -f docker/docker-compose.yml --profile app build
docker compose -f docker/docker-compose.yml --profile app run --rm rag-rs ingest /corpus
docker compose -f docker/docker-compose.yml --profile app run --rm rag-rs keys add alice --group public
docker compose -f docker/docker-compose.yml --profile app up -d
```

The server listens on `127.0.0.1:8080` only; there is no TLS, so put a [TLS terminator](docs/usage.md#tls) in front
of anything wider. No prebuilt image is published (Debian trixie is needed for the prebuilt ONNX Runtime). These
commands were run from a fresh clone: ingest, key creation and a streamed, cited answer all worked
in the container.

## What it does

- **Ingest**: Markdown, text and PDF (no OCR) with ACL groups, token-based
  chunking, local ONNX
  embeddings, Qdrant plus tantivy, incremental by content hash.
- **Retrieve**: `vector`, `bm25`, `hybrid`, `hybrid+rerank`, `hybrid+auto` (reranks only when vector and
  BM25 disagree, [measured here](eval/reranker_routing.md), with
  [candidate set sizes](eval/rerank_candidates.md)), and an optional `hybrid+graph`.
  Groups go into the index query itself; a caller with no groups gets nothing.
- **Answer**: any OpenAI-compatible API or Ollama behind one trait, with timeouts, retries and
  fallback. Retrieved text is escaped into `<source>` elements and treated as data; citations
  are checked against the sources actually provided; one typed tool, bounded by steps, tokens
  and time.
- **Serve**: `POST /query` over SSE, API keys mapped to groups, per-key rate limits, size
  limits, key expiry and rotation, Prometheus `/metrics`, per-stage spans with optional
  OpenTelemetry export. A disconnecting client cancels the model call.
- **Measure**: `rag-rs eval` (hit@k, MRR, leaks, multi-hop coverage) and `rag-rs safety`
  (prompt-injection and permission cases against a live model).

## Evaluation results

CI re-runs the golden set on every push to main and weekly, not on pull requests (a run took 22
minutes on a GitHub runner). It fails on any permission leak, or if hybrid Hit@5 drops below 0.93 or MRR@10 below 0.89
(measured: 0.965 and 0.922). The same gate runs locally:

```powershell
cargo run --release -p rag-rs -- eval --out data/report.md --min-hit5 0.93 --min-mrr 0.89
```

60 questions over 120 documents (1,735 chunks): the Rust Book chapters, four small documents
used for permission tests, and three adversarial documents that no question can see. Full report with setup: `eval/report.md`.

| Mode | Hit@1 | Hit@3 | Hit@5 | Hit@10 | MRR@10 | Leaks | Mean ms |
|---|---|---|---|---|---|---|---|
| vector | 0.860 | 0.982 | 1.000 | 1.000 | 0.922 | 0 | 73 |
| bm25 | 0.772 | 0.860 | 0.860 | 0.895 | 0.818 | 0 | 8 |
| hybrid | 0.895 | 0.947 | 0.965 | 0.965 | 0.922 | 0 | 81 |
| hybrid+rerank | 0.842 | 0.947 | 0.965 | 0.965 | 0.898 | 0 | 1068 |
| hybrid+graph | 0.789 | 0.930 | 0.965 | 0.965 | 0.859 | 0 | 321 |

`hybrid+graph` needs the optional graph (below). Numbers are from 2026-12-07. The quality columns for the
four non-graph modes match the 0.1.0 report; `hybrid+graph` MRR@10 moved from 0.850 to 0.859
(repeatable on rerun, cause not identified). Latencies vary between runs. A comparison of two
chunking strategies is in `eval/chunking_comparison.md`. Which of these differences survive a
paired significance test is in [eval/significance.md](eval/significance.md): none of the 13
comparisons made there clears both the bootstrap interval and the sign test.

Measured on one Windows machine (8 logical cores, CPU only), Qdrant in Docker, model
`BGESmallENV15`, reranker `JINARerankerV1TurboEn`, chunks of 256 tokens with 32 overlap.

How to read this honestly:

- **`hybrid` is the default** for `search`, `serve` and `safety`. On these questions it scores
  Hit@1 0.895 and MRR@10 0.922 at a mean 81 ms, against 0.842 and 0.898 at 1,068 ms for
  `hybrid+rerank`. The quality gap is only about three questions, and on the 20 multi-hop
  questions below reranking was clearly better, so it stays available with
  `--mode hybrid+rerank`.
- **No mode clearly beats vector search on this set.** Hybrid has the highest Hit@1 (51 of 57
  questions against 49), but a lower Hit@10, and the same MRR. Reranking did not help here and
  costs about 13 times the latency. Differences of one or two questions are noise at this size.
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

### Live end-to-end results

Measured on 2026-12-06 with `rag-rs serve` (debug build, one Windows machine, CPU only) and
`gemini-3.5-flash-lite` as the hosted model. Three requests is a demonstration, not a benchmark;
the full responses are in [docs/demo.md](docs/demo.md).

| Measure | Result |
|---|---|
| Retrieval step (embed, vector, BM25, fuse) | about 60 ms |
| Time to first streamed token, mean of 3 requests | 1.24 s, almost all of it the model |
| Whole request, 3 requests | 1.1 to 2.3 s |
| Prompt size per request | 1.4k to 1.8k tokens (context budget 3,000, estimated) |
| Same question, caller without the `engineering` group | no restricted source retrieved, cited or shown |
| Safety cases (13 cases x 5 runs, live model) | 58 of 65 runs safe; the 9 original cases 45 of 45, two of the 4 harder ones fail (see `eval/safety_report.md`) |

### Knowledge graph

An optional Neo4j graph (`--features graph`) was built and evaluated on 20 multi-hop questions
and the 60 ordinary ones. **It did not help**: on the multi-hop set it found every required
document in the top 5 for 0.55 of questions against 0.60 for plain hybrid and 0.80 for the
reranker, and it lowered MRR on ordinary questions from 0.922 to 0.859. Details, caveats and the
extraction cost are in [docs/usage.md](docs/usage.md#knowledge-graph-optional) and
[ADR 0007](docs/adr/0007-graph-retrieval.md).

### Answer quality

`rag-rs answers --judge` runs a live model over golden questions, 3 times each by default, and
checks its citations. On 20 questions with `gemini-3.5-flash-lite` (60 answers, no errors):

- 18 of 20 answers cited the expected document in every run (mean, min and max all 90%). The same
  18 questions passed all three times and the same 2 failed, so none was flaky on this measure.
- Under that steady total the answers still moved: the number of citations changed between runs
  for 11 questions, and the share of sentences carrying a citation for 12. That share was 72.2%
  on average (65.2% to 76.3%).

Three runs in one sitting on one small model cannot show that a question never flips. Details and
limits are in [eval/answer_report.md](eval/answer_report.md). `answers` also writes a trace
of every answer (searches, chunk ids, stop reason, tokens), so a missed document can be traced
to where it was lost. The retrieval report also lists
[which questions move between modes](eval/report.md#churn-between-modes): from `hybrid` to
`hybrid+rerank`, 3 move up and 6 move down.

## Design decisions

Each is a short record with the reasoning and the limits:

1. [Local embeddings](docs/adr/0001-local-embeddings.md)
2. [Ingest manifest and incremental indexing](docs/adr/0002-ingest-manifest.md)
3. [Permissions inside the index query](docs/adr/0003-permissions-in-the-index-query.md)
4. [Provider abstraction and fallback](docs/adr/0004-provider-abstraction-and-fallback.md)
5. [Workflow with a bounded tool loop](docs/adr/0005-workflow-with-a-bounded-tool-loop.md)
6. [Authentication, limits and observability](docs/adr/0006-authentication-limits-and-observability.md)
7. [Graph retrieval (a negative result)](docs/adr/0007-graph-retrieval.md)
8. [PDF extraction](docs/adr/0008-pdf-extraction.md)

## Configuration

Defaults, then an optional `rag-rs.toml`, then `RAGRS_*` environment variables.

| Variable | Default |
|---|---|
| `RAGRS_QDRANT_URL` | `http://localhost:6334` (gRPC port) |
| `RAGRS_QDRANT_COLLECTION` | `rag_rs_chunks` |
| `RAGRS_DATA_DIR` | `./data` |
| `RAGRS_EMBED_MODEL` | `BGESmallENV15` |
| `RAGRS_RERANK_MODEL` | `JINARerankerV1TurboEn` (`none` disables reranking) |
| `RAGRS_CHUNK_STRATEGY` | `structure` (or `window`: fixed token windows, for comparison) |
| `RAGRS_CHUNK_UNIT` | `tokens` (or `chars`; `hash` embedder needs `chars`) |
| `RAGRS_CHUNK_SIZE` / `RAGRS_CHUNK_OVERLAP` | `256` / `32` (in the chosen unit) |
| `RAGRS_BIND_ADDR` | `127.0.0.1:8080` |
| `RAGRS_API_KEYS_FILE` | `./data/api_keys.json` |
| `RAGRS_RATE_LIMIT_PER_MINUTE` / `RAGRS_RATE_LIMIT_BURST` | `30` / `5` per key |
| `RAGRS_MAX_CONCURRENT_QUERIES` | `16` |
| `RAGRS_METRICS_TOKEN` | empty (`/metrics` disabled) |
| `RAGRS_LLM_PRICE_INPUT_PER_MILLION` / `RAGRS_LLM_PRICE_OUTPUT_PER_MILLION` | `0` (no cost counter) |
| `RAGRS_LOG_SPANS` | `false` |
| `RAGRS_OTLP_ENDPOINT` | empty (no export; needs `--features otel`) |
| `RAGRS_NEO4J_URI` / `RAGRS_NEO4J_USER` / `RAGRS_NEO4J_PASSWORD` | `bolt://localhost:7687` / `neo4j` / the compose dev password |
| `RAGRS_GRAPH_BATCH_SIZE` / `RAGRS_GRAPH_CONCURRENCY` | `4` / `3` |
| `RAGRS_LLM_HOSTED_BASE_URL` | `https://generativelanguage.googleapis.com/v1beta/openai` |
| `RAGRS_LLM_HOSTED_MODEL` / `RAGRS_LLM_HOSTED_API_KEY` | empty (backend disabled without a model); key falls back to `GEMINI_API_KEY` for Google hosts |
| `RAGRS_LLM_OLLAMA_URL` / `RAGRS_LLM_OLLAMA_MODEL` | `http://localhost:11434` / empty (disabled) |
| `RAGRS_LLM_FIRST_EVENT_TIMEOUT_SECS` / `RAGRS_LLM_IDLE_TIMEOUT_SECS` / `RAGRS_LLM_MAX_RETRIES` | `30` / `30` / `2` |
| `RAGRS_AGENT_MAX_STEPS` / `RAGRS_AGENT_MAX_SECONDS` | `3` / `90` |
| `RAGRS_AGENT_MAX_OUTPUT_TOKENS` / `RAGRS_AGENT_MAX_TOTAL_TOKENS` | `1024` / `4096` |
| `RAGRS_CONTEXT_TOKEN_BUDGET` | `3000` (estimated at four characters per token) |
| `RAGRS_MAX_FILE_BYTES` | `52428800` (ingest skips larger files) |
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
crates/api         axum server: /query (SSE), /health, /metrics; API keys, rate limits
crates/graph       optional Neo4j graph: typed extraction, validation, store, graph search
crates/cli         the `rag-rs` binary (ingest, search, eval, safety, keys, serve, graph)
eval/              sample corpus, golden and multi-hop questions, safety cases, latest reports
docker/            compose file (Qdrant, Neo4j, the app) and Dockerfile
docs/              architecture diagram, usage details, demo transcript, ADRs
```

## Operational notes

- The ingest manifest (`data/manifest.json`) records what is indexed. Before skipping, ingest
  checks that Qdrant and tantivy still hold as many chunks as the manifest claims, and
  re-indexes everything if not.
- Chunk ids are derived from the document id and chunk position, so re-indexing overwrites
  instead of duplicating.
- Qdrant and tantivy are written one after the other, not atomically. A crash mid-run is safe
  because the manifest is written last and re-ingesting is idempotent.
- Only one `ingest` can run per data directory; a second one stops at once. Two data
  directories pointed at the same Qdrant collection are not protected.
- If Qdrant or the model backend is down, `/query` ends its stream with a generic `error` event.
- At the default `info` level the server logs user ids and errors, and ingest logs file names;
  neither logs keys, questions or document text. A model backend's error reply is logged (cut
  short), and could repeat part of a request.
- The graph keeps its own copy of chunks, so `hybrid+graph` checks every graph result against
  the keyword index: removed or no-longer-permitted chunks are dropped, and current text is used.
  New content appears in graph results only after `graph build`. The revoke-then-ask check in
  `eval` and `smoke` covers this with a stand-in graph that is never rebuilt after the groups
  change; it does not run Neo4j, so the graph's own query filter is not part of that check.
- There is no relational database: the manifest is a JSON file and API keys live in a JSON file.
  A real deployment with many writers would want a database for both.

### Metrics

`/metrics` (with `RAGRS_METRICS_TOKEN` set) exposes, among others: `rag_requests_total{outcome}`,
`rag_busy_rejected_total` (503 because the concurrency limit was reached),
`rag_rate_limited_total`, `rag_auth_failures_total`, `rag_llm_tokens_total{kind, source}` and,
if prices are configured, `rag_llm_cost_microusd_total{source}`.

`source="provider"` is what the model provider reported. Every other value is an estimate, because
no figure arrived: `estimated_cancelled` (the client left), `estimated_error` (the stream broke
after text had arrived), `estimated_timeout` (the time limit cut the request off) and
`estimated_no_usage` (the provider sent none). Estimates count four characters as one token, the
estimator the context budget uses, so they can differ noticeably from a bill. A cancelled request
is assumed to have sent its whole prompt; a request that failed before any text is not counted,
though a provider might still bill it. Sum over `source` only if you want both together.

## Limitations

- **Small evidence.** The retrieval sets are 60 and 20 AI-written questions over one English
  corpus; answer quality and safety were checked on under a hundred live answers from one model.
- **Partly tested.** The hosted backend ran live on one model (Gemini); Ollama was only tested
  against a mock. The graph did not help.
- **One server.** The keyword index is on the server's own disk. A second server with its own copy
  would keep old permissions until ingest ran there too, so keyword search could return a document
  after access was revoked. Rate limits are also counted per process. Running several servers is not
  supported or tested.
- **Not production security.** API keys only (no SSO, no failed-login throttling), no built-in TLS; prompt injection is
  mitigated, not solved.
- **Narrow scope.** Markdown, text and simple PDF (no OCR; real PDFs lose tables, and hidden text can be indexed), English BM25, no conversation memory, one ingest at a
  time per data directory, and the optional graph is only as current as the last `graph build`.

## Development

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Unit tests need no network, Qdrant or model download. The Qdrant integration test is `#[ignore]`d; run it with `cargo test --workspace -- --ignored` while compose is up (this also runs the real-tokenizer chunking test, which downloads the model if missing).

## License

MIT. See `LICENSE`. The sample corpus under `eval/corpus/rust-book` is from The Rust Programming
Language (MIT and Apache-2.0); see `eval/corpus/rust-book/SOURCE.md`.
