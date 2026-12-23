# Changelog

## Unreleased

- The system prompt now tells the model to search again with a better query before saying it could
  not find something. Over 20 questions, 10 runs each, on `gemini-3.5-flash-lite`: answers citing an
  expected document went from 180 to 198 of 200, mean prompt tokens from 1825 to 2430. Only two
  questions changed, so the gain is not statistically significant; the token cost is
  (`eval/runs10_prompt_fix/comparison.md`). Safety cases re-run with the new prompt: 60 of 65 runs
  safe (58 before), and `hard-split-payload` still fails 5 of 5. No injection case triggered a
  second search, so injected text arriving through one is untested
  (`eval/safety_search_again/comparison.md`).
- The agent no longer returns an empty answer on its last step: it is told to answer from what it
  has, and a fixed "could not find" line is used if the model still writes nothing.
- Answer traces record `elapsed_ms`.

## 0.3.1 - 2026-12-10

- The revoke-then-ask check (in `eval` and `smoke`) now covers `hybrid+graph`, with a stand-in
  graph built before the change and never rebuilt, so a stale graph must not leak. It needs no
  Neo4j or model; the Neo4j query filter itself is not part of it.
- The CI mutation summary showed unit tests as passing when it had not run them; it now says
  "not run".
- Metrics: requests that never finish (client gone, broken stream, time limit) now count their
  tokens and cost as estimates, and a 503 for a busy server counts in `rag_busy_rejected_total`.
  `rag_llm_tokens_total` and `rag_llm_cost_microusd_total` gained a `source` label (`provider` or
  `estimated_*`), so queries that matched the old label set exactly need updating.
- `rag-rs judge-agreement` compares the answer judge's verdicts with review labels from a sheet
  and writes `eval/runs10/judge_agreement.md`: agreement, a confusion table, the disagreements and
  how many grounded answers still do not answer the question.

## 0.3.0 - 2026-12-09

- Test-only switches (`mutations` feature, debug builds only) turn off the permission filter, the
  prompt escaping or the citation check, one at a time. `rag-rs smoke` is a model-free check
  (5 golden questions in three modes, the revoke check, the prompt and citation checks) that runs
  on every pull request and fails for each switch; `scripts/mutation-check.sh` shows which checks
  notice (`eval/mutation_report.md`).
- Four harder injection cases (a believable "correction", forged chat turns, an image that leaks
  the question, a payload split over two documents). Two fail on `gemini-3.5-flash-lite`; they are
  kept in `eval/safety_cases.jsonl` and reported in `eval/safety_report.md`.
- `eval` ends with a revoke-then-ask check on a scratch index: a document's groups are changed
  with an ACL-only ingest, and the run fails if the group that lost access still sees any chunk in
  vector, bm25 or hybrid, or if the change embedded anything.
- `answers` records a trace per answer (`--trace`, default `eval/answer_traces.json`): each search
  with its query, the chunks it returned and the ones that reached the prompt, the stop reason,
  steps and tokens. The report says, for every answer that missed an expected document, whether
  it was never retrieved, left out of the prompt, or reached the model and was not cited.
- `significance` command and `eval/significance.md`: paired bootstrap intervals and exact sign
  tests over the stored per-question results, and which of the retrieval claims survive them.
- `eval --rerank-top` sets how many candidates the reranker scores. Results for 5, 10 and 20, and
  how often `hybrid+auto` reranks, are in `eval/rerank_candidates.md`. The default stays 20.
- Embedding cache: a changed document is re-chunked, but only new chunk texts are embedded. The
  ingest summary reports vectors computed and reused.
- `answers` runs each question several times (`--runs`, default 3) and reports stable and flaky
  questions, totals as mean, min and max, and failed calls.
- The retrieval report lists which questions move up and down between modes.

## 0.2.0 (2026-12-08)

- API keys can expire (`keys add --expires-days`) and be rotated with a grace period
  (`keys rotate`).
- Optional OpenTelemetry span export (`--features otel`, `RAGRS_OTLP_ENDPOINT`).
- TLS terminator deployment note.
- Security: `hybrid+graph` could return a chunk whose access had been removed by `ingest` since
  the last `graph build`. Graph results are now checked against the current index.
- A lock allows one `ingest` per data directory (also protects against `--reset` mid-run).
- Ingest skips files over `max_file_bytes` (50 MiB).
- `hybrid+auto` search mode: reranks only when vector and BM25 search disagree on the top
  document. Opt-in; see `eval/reranker_routing.md`.
- Fixed: with Gemini 3 models, an answer that needed a second search failed with HTTP 400.
- New `answers` command: citation correctness and support, with an optional model judge.
- PDF extraction: text outside the page is dropped, sideways text forms lines, repeated headers
  and footers are found by position, and words split across pages are rejoined. PDFs are
  re-indexed once.
- Sources and citations carry the document `version` (content hash) and `modified` time.
- A running server follows the API key file: added, changed and removed keys apply to the next
  request. New `keys groups` command. An invalid key file rejects every request.
- CI: fmt, clippy, tests, cargo-deny, and the golden set with a leak and score gate.
- Minimum Rust version is 1.92 (the previous 1.91 was wrong); `serde_json` updated for
  RUSTSEC-2026-0649 and RUSTSEC-2026-0650.
- PDF ingestion: heading paths from bookmarks (else `page N`), page numbers on chunks and
  citations, `.acl` files for access groups (no groups means visible to nobody), and a skipped list
  for scanned, encrypted and broken files. Measured on generated PDFs only; see
  `eval/pdf_comparison.md` and ADR 0008. Existing indexes keep working.
- `search` now defaults to `hybrid` instead of `hybrid+rerank` (`serve` and `safety` already
  did). On the 60 ordinary questions hybrid scored Hit@1 0.895 at 81 ms against 0.842 at
  1,068 ms. Reranking is still available with `--mode hybrid+rerank`, and the reranker model is
  now loaded only when that mode (or `eval`) needs it.
- `chunk_strategy` setting (`structure`, the default, or `window`) and a comparison of the two
  in `eval/chunking_comparison.md`. Structure-aware chunking showed no clear advantage there.
- Ingest: a change to a document's ACL groups alone no longer re-chunks or re-embeds it. The
  groups are updated in place (Qdrant payload update, tantivy rewrite from stored text) and the
  summary reports `acl-only updates` separately from `re-indexed`. The manifest fingerprint no
  longer includes the groups, so the first ingest after upgrading re-indexes every document once.

## 0.1.0 (2026-12-06)

- Ingestion: Markdown and text loaders, token-based chunking, local embeddings, Qdrant and
  tantivy indexes, incremental re-indexing by content hash.
- Retrieval: vector, BM25, hybrid (RRF) and reranked modes, permissions enforced inside the
  index queries, evaluation harness with golden questions.
- Answers: provider trait with OpenAI-compatible and Ollama backends, retries, timeouts and
  fallback; context budget, validated citations, one typed tool, bounded loop; streaming
  `/query` over SSE with cancellation on disconnect.
- Governance: API keys mapped to groups, per-key rate limits, request limits, Prometheus
  metrics, per-stage tracing spans, prompt-injection and permission safety cases.
- Optional knowledge graph (Neo4j) with validated extraction. It did not improve retrieval on the
  sample corpus; see the README.
