# rag-rs

A document question-answering system in Rust, built in phases: hybrid retrieval (vector plus
keyword), permissions-aware search, cited streaming answers, tracing and an evaluation harness.

Status: early. Phases 0 and 1 are implemented (workspace, configuration, ingestion and
indexing). Retrieval, answering, the API, permissions enforcement and evaluation are planned and
do not exist yet. Nothing here reports benchmark numbers because none have been measured.

## What works today

`rag-rs ingest <path>` indexes a folder of Markdown and text files:

- Loads `.md`, `.markdown` and `.txt` (UTF-8). Other extensions are counted and skipped.
- Reads an optional front matter block with `title:` and `acl:` (comma-separated groups). This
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

## Quickstart

Requires Rust (stable, edition 2024) and Docker.

```powershell
docker compose -f docker/docker-compose.yml up -d
cargo run -p rag-rs -- ingest ./corpus
cargo run -p rag-rs -- ingest ./corpus   # second run: nothing to do
cargo run -p rag-rs -- status
```

The first ingest downloads the embedding model from Hugging Face into `data/models`.
Set `RAGRS_EMBED_MODEL=hash` and `RAGRS_CHUNK_UNIT=chars` to use an offline test embedder
instead (poor quality, for trying the pipeline only).

## Configuration

Defaults, then an optional `rag-rs.toml`, then `RAGRS_*` environment variables.

| Variable | Default |
|---|---|
| `RAGRS_QDRANT_URL` | `http://localhost:6334` (gRPC port) |
| `RAGRS_QDRANT_COLLECTION` | `rag_rs_chunks` |
| `RAGRS_DATA_DIR` | `./data` |
| `RAGRS_EMBED_MODEL` | `BGESmallENV15` |
| `RAGRS_CHUNK_UNIT` | `tokens` (or `chars`; `hash` embedder needs `chars`) |
| `RAGRS_CHUNK_SIZE` / `RAGRS_CHUNK_OVERLAP` | `256` / `32` (in the chosen unit) |
| `RAGRS_LOG_LEVEL` / `RAGRS_LOG_FORMAT` | `info` / `text` (or `json`) |

## Layout

```
crates/core        domain types, config, tracing setup
crates/embed       Embedder trait, fastembed implementation, offline test embedder
crates/retrieval   Qdrant and tantivy index schemas and writers (search arrives in phase 2)
crates/ingest      loaders, chunker, manifest, ingest pipeline
crates/cli         the `rag-rs` binary
corpus/            small original sample documents (fictional company, no real data)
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
- One corpus root per data directory: source ids are paths relative to the root.
- Only one ingest can run at a time per data directory (tantivy writer lock).
- Search, answering and permission enforcement are not implemented.

## Development

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Unit tests need no network, Qdrant or model download. The Qdrant integration test is `#[ignore]`d; run it with `cargo test --workspace -- --ignored` while compose is up (this also runs the real-tokenizer chunking test, which downloads the model if missing).

## License

MIT. See `LICENSE`.
