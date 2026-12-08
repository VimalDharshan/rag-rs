# Usage details

The commands and the HTTP API in full. The README has the short version.

## Commands and API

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
- Skips unchanged documents by content hash. A document is re-indexed when its bytes, chunk
  settings or embedding model change. If only its ACL groups change, they are updated in place
  with no chunking or embedding; the summary line counts these as "acl-only updates".
- Re-indexing reuses the vector of any chunk text already embedded with the same model
  (`data/embeddings.json`); see [ADR 0002](adr/0002-ingest-manifest.md#embedding-cache).
- `--prune` removes documents whose files disappeared, `--force` re-indexes everything,
  `--reset` wipes both indexes first.

PDF files are read too (text only, no OCR). Section labels come from the PDF's bookmarks, or
`page N` without them, and every chunk records its pages. Scanned, password-protected and broken
PDFs are skipped and listed in the ingest summary. PDFs carry no `acl:` front matter, so groups
come from, in order: `<file>.pdf.acl`; a `.acl` file in the folder or a parent up to the ingest
root; the `--acl-group` flag. With none of these a PDF is visible to nobody. An `.acl` file lists
group names separated by commas or lines. See `eval/pdf_comparison.md` for what is lost compared
with Markdown, and the known problems.

`rag-rs status` shows document and chunk counts in the manifest, tantivy and Qdrant.

`rag-rs search "question" --group engineering` searches as a user with the given groups. The
default mode is `hybrid`; pass `--mode hybrid+rerank` to opt in to reranking (the reranker model
is loaded only then). Modes: `vector`, `bm25`, `hybrid` (reciprocal rank fusion of the two) and
`hybrid+rerank` (a local cross-encoder reorders the top 20). Permission groups are applied
inside the Qdrant filter and the tantivy query, never after retrieval. A caller with no groups
sees nothing.

`rag-rs eval` runs `eval/golden_questions.jsonl` through all four modes and writes
`eval/report.md` and `eval/report.json`.

`rag-rs serve` starts an HTTP server:

- Every entry in `sources` and `citations` carries `version`, the BLAKE3 hash of the file the
  text was indexed from, and `modified`, that file's modification time (UTC, RFC 3339). `modified`
  is the filesystem time, so a fresh clone or copy of a corpus shows when it was copied, not when
  the document was written. It is `null` when unknown: graph results, a document whose index and
  manifest disagree (for example during an ingest), or a server that cannot read the manifest.
  Documents indexed before this feature get both on the next ingest, without re-embedding.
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
- A running server reads the key file on every request, so `keys add`, `keys groups <id> --group
  <group>` and `keys remove <id>` apply to the next request with no restart. An answer already
  streaming finishes with the groups it started with. If the file becomes unreadable or invalid,
  every request is rejected until it is fixed.
- Each key has a token-bucket rate limit (429 with `Retry-After`), the body is capped at 16 KiB,
  questions at 2,000 characters, and queries in flight at a configurable maximum (503).
- `GET /metrics` (Prometheus text) exists only when `RAGRS_METRICS_TOKEN` is set, and needs that
  token as a bearer token. It exports request outcomes, time to first token, per-stage latency
  (`embed`, `vector_search`, `keyword_search`, `fuse`, `rerank`, `search`, `llm_connect`), token
  counters, and a cost counter if you configure prices.
- `RAGRS_LOG_SPANS=true` logs each stage span with its own duration when it closes.

### Key expiry and rotation

- `keys add <id> --group <group> --expires-days 90` makes a key that stops working after 90 days.
  Without the option a key never expires.
- `keys rotate <id>` prints a new key and keeps the old one for 24 hours (`--grace-hours`, `0`
  revokes it at once). Only one old key is kept. A key that has an expiry needs `--expires-days`
  on rotation.
- `keys list` shows expiry times, and `keys remove <id>` revokes the current and the old key.
- Versions up to 0.1.0 ignore expiry, so do not point an older binary at the same key file.

### OpenTelemetry (optional)

Build with `--features otel` and set `RAGRS_OTLP_ENDPOINT=http://localhost:4318` to send spans
over OTLP/HTTP to a collector. Only spans are sent (stage names, retrieval mode, `top_k`,
timings), not log events. Metrics stay on `/metrics`. This was checked against a local test
receiver, not against a real collector.

### TLS

The server speaks plain HTTP and binds to loopback by default. For anything wider, keep it on
loopback and put a TLS terminator on the same host; API keys travel in a header, so they must
never cross a network unencrypted. With [Caddy](https://caddyserver.com/docs/automatic-https)
this Caddyfile is enough, given a public DNS name for the host and ports 80 and 443 open:

```
rag.example.com {
    reverse_proxy 127.0.0.1:8080
}
```

Caddy [flushes `text/event-stream` responses immediately](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy#streaming),
so answers still stream. With another proxy, turn response buffering off for `/query`. This
setup comes from the Caddy documentation and was not run here.

`rag-rs safety` runs `eval/safety_cases.jsonl` through the whole answer pipeline with a live
model: prompt-injection documents (an override instruction, a forged `</source>` closing tag,
a request to print the system prompt and to search for restricted material) and permission
cases. It writes `eval/safety_report.md`. Each case runs several times because model output
varies, and the report says whether the attack actually reached the model.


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
questions it is worse than hybrid (MRR 0.859 against 0.922), and it adds latency (mean 321 ms
against 81 ms). With 20 questions, one question is 5 points, so only the gap to the reranker
and the ordinary-question drop are large enough to mean much. Permission leaks stayed at 0.

Possible reasons, not tested: the Rust Book already links related ideas inside single chapters,
so a vector search often lands on both documents anyway; entity matching by exact name misses
paraphrased questions; and the extraction is noisy. About 13 percent of the items the model
proposed in the first full pass were rejected by validation (most often relations pointing at
entities that were not accepted), and the graph is still not clean. One chunk of 1,735 could not
be extracted at all. Building the whole graph used about 1.25 million prompt and 0.46 million
completion tokens across four passes, with `gemini-3.5-flash-lite`.

